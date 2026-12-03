// Comparing two texts line by line, for the previewer's Compare.
//
// Myers' algorithm, the one behind `git diff`: the shortest list of lines to
// delete and add that turns one text into the other. Lines the two share at
// the start and the end are set aside first, which is most of a typical
// change. The search is given a limit (MAX_EDITS): two texts that differ in
// more lines than that are said to be too different to align, and are shown
// as all of one replaced by all of the other, rather than making the page
// wait. What is kept per step is only the part of the search that step can
// reach, so memory grows with the number of edits, not with the file.
//
// Pure: used by the page and by the tests.

export const MAX_EDITS = 2000;
export const MAX_LINES = 50_000;

/** Split into lines without their endings; a final newline adds no empty line. */
export function splitLines(text) {
  const s = String(text ?? '');
  if (!s) return [];
  const lines = s.split(/\r\n|\n|\r/);
  if (lines[lines.length - 1] === '') lines.pop();
  return lines;
}

/**
 * The edit script from `a` to `b` (arrays of lines): runs of
 * { op: 'eq' | 'del' | 'add', a: index in a, b: index in b, n: length }.
 * { tooDifferent: true } when more than `maxEdits` lines differ.
 */
export function diffLines(a, b, { maxEdits = MAX_EDITS } = {}) {
  // Lines become numbers, so the search compares numbers.
  const ids = new Map();
  const id = (s) => {
    let v = ids.get(s);
    if (v === undefined) {
      v = ids.size;
      ids.set(s, v);
    }
    return v;
  };
  const A = Int32Array.from(a, id);
  const B = Int32Array.from(b, id);
  let pre = 0;
  while (pre < A.length && pre < B.length && A[pre] === B[pre]) pre++;
  let suf = 0;
  while (suf < A.length - pre && suf < B.length - pre && A[A.length - 1 - suf] === B[B.length - 1 - suf]) suf++;
  const a2 = A.subarray(pre, A.length - suf);
  const b2 = B.subarray(pre, B.length - suf);
  const middle = myers(a2, b2, maxEdits);
  if (!middle) return { tooDifferent: true, edits: a2.length + b2.length };
  const ops = [];
  const push = (op, ai, bi) => {
    const last = ops[ops.length - 1];
    if (last && last.op === op && last.a + (op === 'add' ? 0 : last.n) === ai && last.b + (op === 'del' ? 0 : last.n) === bi) last.n++;
    else ops.push({ op, a: ai, b: bi, n: 1 });
  };
  for (let i = 0; i < pre; i++) push('eq', i, i);
  for (const e of middle) push(e.op, e.a + pre, e.b + pre);
  for (let i = 0; i < suf; i++) push('eq', A.length - suf + i, B.length - suf + i);
  return { ops };
}

function myers(a, b, maxEdits) {
  const n = a.length;
  const m = b.length;
  if (!n && !m) return [];
  if (!n) return Array.from({ length: m }, (_, i) => ({ op: 'add', a: 0, b: i }));
  if (!m) return Array.from({ length: n }, (_, i) => ({ op: 'del', a: i, b: 0 }));
  const max = Math.min(n + m, maxEdits);
  const off = max + 1;
  const v = new Int32Array(2 * max + 3);
  const trace = [];
  let found = -1;
  outer: for (let d = 0; d <= max; d++) {
    // Only diagonals -d-1 .. d+1 can be read while going back over step d.
    trace.push(v.slice(off - d - 1, off + d + 2));
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[off + k - 1] < v[off + k + 1]) ? v[off + k + 1] : v[off + k - 1] + 1;
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) {
        x++;
        y++;
      }
      v[off + k] = x;
      if (x >= n && y >= m) {
        found = d;
        break outer;
      }
    }
  }
  if (found < 0) return null;
  const edits = [];
  let x = n;
  let y = m;
  for (let d = found; d >= 0; d--) {
    const t = trace[d];
    const at = (k) => t[k + d + 1];
    const k = x - y;
    const prevK = k === -d || (k !== d && at(k - 1) < at(k + 1)) ? k + 1 : k - 1;
    const prevX = d === 0 ? 0 : at(prevK);
    const prevY = prevX - prevK;
    while (x > prevX && y > prevY) {
      edits.push({ op: 'eq', a: x - 1, b: y - 1 });
      x--;
      y--;
    }
    if (d > 0) {
      if (x === prevX) edits.push({ op: 'add', a: x, b: y - 1 });
      else edits.push({ op: 'del', a: x - 1, b: y });
    }
    x = prevX;
    y = prevY;
  }
  return edits.reverse();
}

/**
 * Rows for a side-by-side view: { kind, left, right } with left/right
 * { n: line number from 1, text } or null. Deleted and added lines next to
 * each other are paired as one changed row each, the way a reader reads them.
 */
export function sideBySide(a, b, result) {
  const rows = [];
  if (result.tooDifferent) {
    for (let i = 0; i < Math.max(a.length, b.length); i++) {
      rows.push({
        kind: 'chg',
        left: i < a.length ? { n: i + 1, text: a[i] } : null,
        right: i < b.length ? { n: i + 1, text: b[i] } : null,
      });
    }
    return rows;
  }
  const ops = result.ops;
  for (let i = 0; i < ops.length; i++) {
    const o = ops[i];
    if (o.op === 'eq') {
      for (let j = 0; j < o.n; j++) rows.push({ kind: 'eq', left: { n: o.a + j + 1, text: a[o.a + j] }, right: { n: o.b + j + 1, text: b[o.b + j] } });
    } else if (o.op === 'del' && ops[i + 1]?.op === 'add') {
      const add = ops[++i];
      const pairs = Math.max(o.n, add.n);
      for (let j = 0; j < pairs; j++) {
        rows.push({
          kind: j < o.n && j < add.n ? 'chg' : j < o.n ? 'del' : 'add',
          left: j < o.n ? { n: o.a + j + 1, text: a[o.a + j] } : null,
          right: j < add.n ? { n: add.b + j + 1, text: b[add.b + j] } : null,
        });
      }
    } else if (o.op === 'del') {
      for (let j = 0; j < o.n; j++) rows.push({ kind: 'del', left: { n: o.a + j + 1, text: a[o.a + j] }, right: null });
    } else {
      for (let j = 0; j < o.n; j++) rows.push({ kind: 'add', left: null, right: { n: o.b + j + 1, text: b[o.b + j] } });
    }
  }
  return rows;
}

/** Lines added, deleted and changed, as a reader counts them in the rows. */
export function diffStats(rows) {
  const s = { same: 0, changed: 0, added: 0, deleted: 0 };
  for (const r of rows) {
    if (r.kind === 'eq') s.same++;
    else if (r.kind === 'chg') s.changed++;
    else if (r.kind === 'add') s.added++;
    else s.deleted++;
  }
  return s;
}

/**
 * Inside a changed row: the part both lines share at the start and the end,
 * so that only what changed is marked. [prefix, suffix] lengths.
 */
export function changedSpan(left, right) {
  let p = 0;
  while (p < left.length && p < right.length && left[p] === right[p]) p++;
  let s = 0;
  while (s < left.length - p && s < right.length - p && left[left.length - 1 - s] === right[right.length - 1 - s]) s++;
  return [p, s];
}

/** Indices of the rows where a change begins: what "next change" steps through. */
export function changeStarts(rows) {
  const out = [];
  for (let i = 0; i < rows.length; i++) if (rows[i].kind !== 'eq' && (i === 0 || rows[i - 1].kind === 'eq')) out.push(i);
  return out;
}

// ------------------------------------------------------------------- hex

/** "0000001a": an offset as eight hexadecimal digits (more when it needs them). */
export function hexOffset(n) {
  return n.toString(16).padStart(8, '0');
}

/**
 * Rows of a hex view: { offset, hex: ['4f', …], ascii } for `bytes` read
 * from `base`. A byte outside printable ASCII is a dot in the text column.
 */
export function hexRows(bytes, base = 0, width = 16) {
  const rows = [];
  for (let i = 0; i < bytes.length; i += width) {
    const hex = [];
    let ascii = '';
    for (let j = i; j < Math.min(i + width, bytes.length); j++) {
      const b = bytes[j];
      hex.push(b.toString(16).padStart(2, '0'));
      ascii += b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : '.';
    }
    rows.push({ offset: base + i, hex, ascii });
  }
  return rows;
}

/** An offset typed by a person: "0x1F", "1f h", "31", or "" for none. */
export function parseOffset(text) {
  const t = String(text ?? '').trim().toLowerCase();
  if (!t) return null;
  let m = /^0x([0-9a-f]+)$/.exec(t) || /^([0-9a-f]+)\s*h$/.exec(t);
  if (m) return parseInt(m[1], 16);
  m = /^\d+$/.exec(t);
  if (m) return parseInt(t, 10);
  if (/^[0-9a-f]+$/.test(t)) return parseInt(t, 16);
  return NaN;
}
