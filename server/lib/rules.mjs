// Organizing rules: "files like this go there", stored in the database and
// run through the operation engine.
//
// A rule is off by default — creating one never starts moving files; it has
// to be enabled explicitly. A dry run walks a folder and returns the step
// list without touching anything, and applying a rule submits each step as
// an ordinary engine operation, so a rule run shows up in the ops ledger
// and can be undone like any other operation.
import fsp from 'node:fs/promises';
import path from 'node:path';

export function ensureRulesTables(db) {
  db.exec(`
    CREATE TABLE IF NOT EXISTS organizing_rule (
      id         INTEGER PRIMARY KEY,
      name       TEXT NOT NULL,
      conditions TEXT NOT NULL DEFAULT '{}',  -- JSON, see matchRuleConditions
      action     TEXT NOT NULL DEFAULT '{}',  -- JSON, see dryRunRule
      enabled    INTEGER NOT NULL DEFAULT 0,  -- auto-run OFF unless explicitly enabled
      created_at INTEGER NOT NULL
    );
  `);
}

function rowToRule(r) {
  if (!r) return null;
  let conditions = {};
  let action = {};
  try {
    conditions = JSON.parse(r.conditions || '{}');
  } catch {
    /* a corrupt row matches nothing rather than everything */
  }
  try {
    action = JSON.parse(r.action || '{}');
  } catch {
    /* same discipline */
  }
  return { id: r.id, name: r.name, conditions, action, enabled: !!r.enabled, created_at: r.created_at };
}

export function createRule(db, { name, conditions = {}, action = {}, enabled = false } = {}) {
  ensureRulesTables(db);
  if (!name) throw new Error('a rule needs a name');
  const res = db
    .prepare('INSERT INTO organizing_rule(name,conditions,action,enabled,created_at) VALUES(?,?,?,?,?)')
    .run(name, JSON.stringify(conditions || {}), JSON.stringify(action || {}), enabled ? 1 : 0, Date.now());
  return getRule(db, Number(res.lastInsertRowid));
}

export function getRule(db, id) {
  ensureRulesTables(db);
  return rowToRule(db.prepare('SELECT * FROM organizing_rule WHERE id=?').get(id));
}

export function listRules(db) {
  ensureRulesTables(db);
  return db.prepare('SELECT * FROM organizing_rule ORDER BY id').all().map(rowToRule);
}

export function deleteRule(db, id) {
  ensureRulesTables(db);
  const res = db.prepare('DELETE FROM organizing_rule WHERE id=?').run(id);
  return { ok: res.changes > 0, id: Number(id) };
}

export function setRuleEnabled(db, id, enabled) {
  ensureRulesTables(db);
  db.prepare('UPDATE organizing_rule SET enabled=? WHERE id=?').run(enabled ? 1 : 0, id);
  return getRule(db, id);
}

// ------------------------------------------------------------- conditions
function globToRegExp(glob) {
  const esc = String(glob).replace(/[.+^${}()|[\]\\]/g, '\\$&').replaceAll('*', '.*').replaceAll('?', '.');
  return new RegExp(`^${esc}$`, 'i');
}

const extOf = (v) => String(v ?? '').replace(/^\./, '').toLowerCase();

/**
 * All present conditions must hold (AND). Candidate:
 * { path, name, ext, isDir, size, mtime, now } — ext may carry its dot,
 * `now` defaults to Date.now() and exists so age checks are testable.
 * Conditions: { nameGlob?, ext?, kind?: 'file'|'dir', minSize?, maxSize?,
 *               minAgeDays? }
 */
export function matchRuleConditions(conditions, candidate) {
  const c = conditions || {};
  if (c.nameGlob && !globToRegExp(c.nameGlob).test(candidate.name || '')) return false;
  if (c.ext !== undefined && extOf(c.ext) !== extOf(candidate.ext)) return false;
  if (c.kind === 'file' && candidate.isDir) return false;
  if (c.kind === 'dir' && !candidate.isDir) return false;
  if (c.minSize !== undefined && !(Number(candidate.size) >= Number(c.minSize))) return false;
  if (c.maxSize !== undefined && !(Number(candidate.size) <= Number(c.maxSize))) return false;
  if (c.minAgeDays !== undefined) {
    const now = candidate.now ?? Date.now();
    if (!(now - Number(candidate.mtime) >= Number(c.minAgeDays) * 86400000)) return false;
  }
  return true;
}

// --------------------------------------------------------------- templates
/**
 * Render an action template for a candidate. Tokens: {name} (stem), {ext}
 * (extension without the dot, 'noext' when there is none), {yyyy} {mm} {dd}
 * from the file's mtime. With { extWithDot: true } (rename actions, where
 * the template builds a file name) {ext} keeps its dot instead.
 */
export function renderRuleTemplate(template, candidate, { extWithDot = false } = {}) {
  const d = new Date(candidate.mtime || Date.now());
  const ext = extOf(candidate.ext);
  const stem = ext ? (candidate.name || '').slice(0, -(ext.length + 1)) : candidate.name || '';
  return String(template)
    .replaceAll('{yyyy}', String(d.getFullYear()))
    .replaceAll('{mm}', String(d.getMonth() + 1).padStart(2, '0'))
    .replaceAll('{dd}', String(d.getDate()).padStart(2, '0'))
    .replaceAll('{ext}', extWithDot ? (ext ? `.${ext}` : '') : ext || 'noext')
    .replaceAll('{name}', stem);
}

// ------------------------------------------------------------------- runs
// dryRunRule(dbOrNothing, rule, folderAbs) — the db argument is accepted so
// callers can pass the handle they already have (and so a numeric rule id
// can be resolved through it), but a dry run needs no engine and touches
// nothing on disk beyond reading the folder listing. The two-argument form
// dryRunRule(rule, folderAbs) works too.
// The walk is NON-RECURSIVE: only the folder's direct entries are
// candidates. Nested organisation is a job for a rule per folder, stated
// here rather than discovered by surprise.
export async function dryRunRule(...args) {
  let db = null;
  let rule;
  let folderAbs;
  if (args.length >= 3) [db, rule, folderAbs] = args;
  else [rule, folderAbs] = args;
  if (typeof rule === 'number') {
    if (!db) throw new Error('a rule id needs the db handle to resolve it');
    rule = getRule(db, rule);
    if (!rule) throw new Error('no such rule');
  }
  const action = rule.action || {};
  const entries = await fsp.readdir(folderAbs, { withFileTypes: true });
  const steps = [];
  for (const e of entries) {
    const from = path.join(folderAbs, e.name);
    const st = await fsp.lstat(from).catch(() => null);
    if (!st) continue;
    const candidate = {
      path: from,
      name: e.name,
      ext: path.extname(e.name),
      isDir: st.isDirectory(),
      size: st.size,
      mtime: st.mtimeMs,
    };
    if (!matchRuleConditions(rule.conditions, candidate)) continue;
    if (action.type === 'move') {
      if (!action.destDir) throw new Error(`rule "${rule.name}": move action needs a destDir`);
      steps.push({ from, to: path.join(action.destDir, e.name), action: 'move', kind: 'move' });
    } else if (action.type === 'move-template') {
      if (!action.template) throw new Error(`rule "${rule.name}": move-template action needs a template`);
      const folderName = renderRuleTemplate(action.template, candidate);
      const base = action.destDir || folderAbs;
      steps.push({ from, to: path.join(base, folderName, e.name), action: 'move-template', kind: 'move' });
    } else if (action.type === 'rename') {
      if (!action.template) throw new Error(`rule "${rule.name}": rename action needs a template`);
      const newName = renderRuleTemplate(action.template, candidate, { extWithDot: true });
      steps.push({ from, to: path.join(folderAbs, newName), action: 'rename', kind: 'rename' });
    } else if (action.type === 'recycle') {
      steps.push({ from, to: null, action: 'recycle', kind: 'delete' });
    } else {
      throw new Error(`rule "${rule.name}": unknown action type ${action.type}`);
    }
  }
  return steps;
}

/**
 * Apply a rule through the operation engine: every step becomes an ordinary
 * submitted operation, so the run is recorded and undoable. A step the
 * engine refuses stops the run with that reason; steps already applied stay
 * in the ledger. Returns { steps, ops }.
 */
export async function applyRule(engine, rule, folderAbs) {
  const steps = await dryRunRule(rule, folderAbs);
  const ops = [];
  for (const step of steps) {
    let op;
    if (step.kind === 'move') {
      // Engine move takes a destination *folder*; the step's `to` is the
      // full target path, so its parent is the folder to hand over.
      op = await engine.submit({ kind: 'move', sources: [step.from], dest: path.dirname(step.to) });
    } else if (step.kind === 'rename') {
      op = await engine.submit({ kind: 'rename', sources: [step.from], dest: step.to });
    } else if (step.kind === 'delete') {
      op = await engine.submit({ kind: 'delete', sources: [step.from] });
    } else {
      throw new Error(`rule step has unknown engine kind ${step.kind}`);
    }
    if (op.status !== 'done') {
      throw new Error(`rule step failed for ${path.basename(step.from)}: ${op.error || op.status}`);
    }
    ops.push(op);
  }
  return { steps, ops };
}
