// Frecency for the palette and the omnibar.
//
// What a person picked before, for the same letters, is the best guess at
// what they want now. Every pick is recorded with the query prefix that led
// to it; ranking is a count discounted by age, so a pick from today outweighs
// three picks from last month. Nothing leaves the machine: it is one table.
const DAY = 86_400_000;

export function ensureFrecencyTables(db) {
  db.exec(`
    CREATE TABLE IF NOT EXISTS frecency (
      item     TEXT NOT NULL,
      prefix   TEXT NOT NULL,
      picks    INTEGER NOT NULL DEFAULT 0,
      last_ts  INTEGER NOT NULL,
      PRIMARY KEY (item, prefix)
    );
  `);
}

/** Record one pick. The prefix is the normalised query that produced it. */
export function recordPick(db, { item, query, ts = Date.now() }) {
  ensureFrecencyTables(db);
  const prefix = String(query || '').trim().toLowerCase();
  const it = String(item || '');
  if (!it) return;
  db.prepare(
    `INSERT INTO frecency(item,prefix,picks,last_ts) VALUES(?,?,1,?)
     ON CONFLICT(item,prefix) DO UPDATE SET picks=picks+1, last_ts=excluded.last_ts`
  ).run(it, prefix, ts);
}

/** Frecency score: picks discounted by whole days since the last pick. */
export function frecencyScore(picks, lastTs, now = Date.now()) {
  const ageDays = Math.max(0, (now - lastTs) / DAY);
  return picks / (1 + ageDays);
}

/**
 * Items previously picked for this query prefix (or a shorter one — a pick
 * made after typing "inv" still counts when the query is "invo"), best first.
 */
export function suggestByFrecency(db, query, { limit = 8, now = Date.now() } = {}) {
  ensureFrecencyTables(db);
  const q = String(query || '').trim().toLowerCase();
  const rows = db.prepare('SELECT item,prefix,picks,last_ts FROM frecency').all();
  const best = new Map();
  for (const r of rows) {
    if (q && !q.startsWith(r.prefix) && !r.prefix.startsWith(q)) continue;
    const score = frecencyScore(r.picks, r.last_ts, now);
    if (!best.has(r.item) || best.get(r.item).score < score) best.set(r.item, { item: r.item, score, picks: r.picks });
  }
  return [...best.values()].sort((a, b) => b.score - a.score).slice(0, limit);
}
