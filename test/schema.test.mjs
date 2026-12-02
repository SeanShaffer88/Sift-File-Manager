// The database's schema has a number, and openDb acts on it.
//
// Until 1.6.1 the number was written and never read: a database of any
// version was stamped with the current one and opened, whatever its tables
// were. Nothing had gone wrong, because no table had ever changed. These tests
// are for the day one does.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { openDb, schemaVersionOf, migrate, ensureTag, SCHEMA_VERSION, MIGRATIONS, SchemaError } from '../server/lib/db.mjs';

async function tmpDb() {
  const dir = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-schema-'));
  return { dir, file: path.join(dir, 'sift.db'), cleanup: () => fsp.rm(dir, { recursive: true, force: true }) };
}

/** Every table and index this build makes, as text, with comments and spacing taken out. */
function shape(db) {
  const rows = db
    .prepare(
      `SELECT type, name, sql FROM sqlite_master
        WHERE name NOT LIKE 'sqlite_%' AND name NOT LIKE 'chunk_fts_%' ORDER BY type, name`
    )
    .all();
  return rows
    .map((r) => `${r.type} ${r.name}: ${String(r.sql || '').replace(/--[^\n]*/g, '').replace(/\s+/g, ' ').trim()}`)
    .join('\n');
}

// What the tables of each schema version look like, as a fingerprint. Schema 3
// is what every release from 1.0.0 to 1.6.0 made: server/lib/db.mjs did not
// change by a byte between them.
const FINGERPRINTS = {
  3: 'a59e87e40d155ddb5e4d46dd2e2656aecacb9716ed0c505a16e667fedff9b7e9',
};

test('a new database is given the current schema number', async () => {
  const t = await tmpDb();
  try {
    const db = openDb(t.file);
    assert.equal(schemaVersionOf(db), SCHEMA_VERSION);
    assert.ok(Number(db.prepare("SELECT value FROM meta WHERE key='created_at'").get().value) > 0);
    db.close();
  } finally {
    await t.cleanup();
  }
});

test('the tables are the ones this schema number stands for', async () => {
  const t = await tmpDb();
  try {
    const db = openDb(t.file);
    const print = crypto.createHash('sha256').update(shape(db)).digest('hex');
    db.close();
    assert.ok(FINGERPRINTS[SCHEMA_VERSION], `no fingerprint is recorded for schema ${SCHEMA_VERSION}`);
    assert.equal(
      print,
      FINGERPRINTS[SCHEMA_VERSION],
      'A table or an index in server/lib/db.mjs has changed. A database made before the change does not have ' +
        'it. Raise SCHEMA_VERSION, add the step to MIGRATIONS that turns the old shape into the new one, and ' +
        'record the new fingerprint here beside the old one.'
    );
    // Every version above the first one recorded has to be reachable.
    const first = Math.min(...Object.keys(FINGERPRINTS).map(Number));
    for (let v = first + 1; v <= SCHEMA_VERSION; v++) {
      assert.equal(typeof MIGRATIONS[v], 'function', `MIGRATIONS has no step to schema ${v}`);
    }
  } finally {
    await t.cleanup();
  }
});

test('a database of the same version is opened as it is, with what was in it', async () => {
  const t = await tmpDb();
  try {
    let db = openDb(t.file);
    const id = ensureTag(db, 'Project/Acme/Urgent', { color: '#ff0000' });
    db.prepare('INSERT INTO tag_assign(path_key,tag_id,assigned_at,portable) VALUES(?,?,?,0)').run('/r/a.md', id, 1);
    db.prepare('INSERT INTO folder_color(path_key,color,created_at) VALUES(?,?,?)').run('/r/Clients', '#00ff00', 1);
    const created = db.prepare("SELECT value FROM meta WHERE key='created_at'").get().value;
    db.close();

    db = openDb(t.file);
    assert.equal(schemaVersionOf(db), SCHEMA_VERSION);
    assert.equal(db.prepare('SELECT COUNT(*) n FROM tag').get().n, 3);
    assert.equal(db.prepare('SELECT COUNT(*) n FROM tag_assign').get().n, 1);
    assert.equal(db.prepare('SELECT color FROM folder_color').get().color, '#00ff00');
    assert.equal(db.prepare("SELECT value FROM meta WHERE key='created_at'").get().value, created, 'not made anew');
    db.close();
  } finally {
    await t.cleanup();
  }
});

test('an older database is taken up one version at a time, and keeps what was in it', async () => {
  const t = await tmpDb();
  try {
    let db = openDb(t.file);
    ensureTag(db, 'Kept');
    db.close();

    const order = [];
    const steps = {
      [SCHEMA_VERSION + 1]: (d) => {
        order.push(SCHEMA_VERSION + 1);
        d.exec('ALTER TABLE tag ADD COLUMN icon TEXT');
      },
      [SCHEMA_VERSION + 2]: (d) => {
        order.push(SCHEMA_VERSION + 2);
        d.exec('CREATE TABLE later (id INTEGER PRIMARY KEY)');
      },
    };
    db = openDb(t.file, { version: SCHEMA_VERSION + 2, steps });
    assert.deepEqual(order, [SCHEMA_VERSION + 1, SCHEMA_VERSION + 2]);
    assert.equal(schemaVersionOf(db), SCHEMA_VERSION + 2);
    assert.equal(db.prepare('SELECT name, icon FROM tag').get().name, 'Kept');
    assert.equal(db.prepare("SELECT COUNT(*) n FROM sqlite_master WHERE name='later'").get().n, 1);
    db.close();

    // Opened again, nothing is run a second time.
    order.length = 0;
    db = openDb(t.file, { version: SCHEMA_VERSION + 2, steps });
    assert.deepEqual(order, []);
    db.close();
  } finally {
    await t.cleanup();
  }
});

test('a step that fails leaves the database at the version before it', async () => {
  const t = await tmpDb();
  try {
    openDb(t.file).close();
    const steps = {
      [SCHEMA_VERSION + 1]: (d) => d.exec('CREATE TABLE first_step (id INTEGER PRIMARY KEY)'),
      [SCHEMA_VERSION + 2]: (d) => {
        d.exec('CREATE TABLE half_done (id INTEGER PRIMARY KEY)');
        throw new Error('the second step went wrong');
      },
    };
    assert.throws(() => openDb(t.file, { version: SCHEMA_VERSION + 2, steps }), /the second step went wrong/);

    const db = new DatabaseSync(t.file);
    assert.equal(schemaVersionOf(db), SCHEMA_VERSION + 1, 'the step that worked is kept, and counted');
    const names = db.prepare("SELECT name FROM sqlite_master WHERE type='table'").all().map((r) => r.name);
    assert.ok(names.includes('first_step'));
    assert.ok(!names.includes('half_done'), 'what the failed step had begun is undone with it');
    db.close();
  } finally {
    await t.cleanup();
  }
});

test('where a step is missing, the database is refused and left at its version', async () => {
  const t = await tmpDb();
  try {
    openDb(t.file).close();
    const steps = { [SCHEMA_VERSION + 2]: () => {} };
    assert.throws(
      () => openDb(t.file, { version: SCHEMA_VERSION + 2, steps }),
      (e) => e instanceof SchemaError && e.code === 'SIFT_SCHEMA_GAP' && e.found === SCHEMA_VERSION
    );
    const db = new DatabaseSync(t.file);
    assert.equal(schemaVersionOf(db), SCHEMA_VERSION);
    db.close();

    const again = openDb(t.file);
    assert.throws(() => migrate(again, { from: SCHEMA_VERSION, to: SCHEMA_VERSION + 1 }), /no step from/);
    again.close();
  } finally {
    await t.cleanup();
  }
});

test('a database from a newer Sift is refused, and nothing in it is changed', async () => {
  const t = await tmpDb();
  try {
    // A newer schema, of which this build knows only that it has a number.
    const newer = new DatabaseSync(t.file);
    newer.exec('CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)');
    newer.exec('CREATE TABLE something_new (id INTEGER PRIMARY KEY, what TEXT)');
    newer.prepare("INSERT INTO meta(key,value) VALUES('schema_version',?)").run(String(SCHEMA_VERSION + 1));
    newer.prepare("INSERT INTO something_new(what) VALUES('kept')").run();
    newer.close();
    const before = fs.readFileSync(t.file);

    assert.throws(
      () => openDb(t.file),
      (e) =>
        e instanceof SchemaError &&
        e.code === 'SIFT_SCHEMA_NEWER' &&
        e.found === SCHEMA_VERSION + 1 &&
        /newer Sift/.test(e.message) &&
        /has not been changed/.test(e.message)
    );

    assert.deepEqual(fs.readFileSync(t.file), before, 'the file is byte for byte what it was');
    const db = new DatabaseSync(t.file);
    const names = db.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name").all().map((r) => r.name);
    assert.deepEqual(names, ['meta', 'something_new'], 'none of this build\'s tables were added to it');
    assert.equal(schemaVersionOf(db), SCHEMA_VERSION + 1, 'and its number was not written over');
    db.close();
  } finally {
    await t.cleanup();
  }
});

test('a version that is not a number is refused, not guessed at', async () => {
  const t = await tmpDb();
  try {
    const odd = new DatabaseSync(t.file);
    odd.exec('CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)');
    odd.prepare("INSERT INTO meta(key,value) VALUES('schema_version','three')").run();
    odd.close();
    assert.throws(() => openDb(t.file), (e) => e instanceof SchemaError && e.code === 'SIFT_SCHEMA_UNREADABLE');
  } finally {
    await t.cleanup();
  }
});
