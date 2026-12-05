// A change to the tags is made while the indexer is writing.
//
// The server and the indexer's worker each have a connection to the one
// database, in WAL mode, with a busy_timeout: a writer that finds another
// writing waits. That is not the whole of it. A transaction that reads first
// and writes later is refused at once when another connection has committed in
// between, timeout or no timeout, because what it read is no longer what is
// there. The tag code made its changes inside a SAVEPOINT, which begins exactly
// that kind of transaction, and several of them read before they write. So a
// pass that took in a file's tags failed now and then with "database is
// locked": about one run of test/api-files.test.mjs in eight, on this machine,
// once the indexer's timing had moved a little.
//
// What is held here: the mechanism, so that the next person does not have to
// find it again; that while a change is being made no other connection can
// save anything; and that a change which reads and then writes goes through
// while a real thread keeps committing.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { once } from 'node:events';
import { Worker } from 'node:worker_threads';
import { openDb, getSetting, setSetting } from '../server/lib/db.mjs';
import { atomically, rekeyPaths } from '../server/lib/tagsync.mjs';

function scratch(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-busy-'));
  const dbs = [];
  t.after(() => {
    for (const db of dbs) {
      try {
        db.close();
      } catch {
        /* closed already */
      }
    }
    fs.rmSync(dir, { recursive: true, force: true });
  });
  const file = path.join(dir, 'sift.db');
  return {
    file,
    open: () => {
      const db = openDb(file);
      dbs.push(db);
      return db;
    },
  };
}

test('the mechanism: a transaction that has read cannot write once another connection has committed', (t) => {
  const { open } = scratch(t);
  const a = open();
  const b = open();
  setSetting(a, 'seen', 0);

  // As the tag code used to begin: a savepoint, then a read.
  a.exec('SAVEPOINT s');
  assert.equal(getSetting(a, 'seen'), 0);
  // The indexer commits something. It need not be anything the other read.
  setSetting(b, 'indexer', 1);
  const t0 = Date.now();
  assert.throws(() => setSetting(a, 'seen', 1), /database is locked/);
  assert.ok(Date.now() - t0 < 2000, 'at once: busy_timeout is 8000 ms, and it was not waited for');
  a.exec('ROLLBACK TO s');
  a.exec('RELEASE s');

  // Asked to write first, the same change goes through: the other connection's
  // commit is already in what it reads.
  setSetting(b, 'indexer', 2);
  atomically(a, 'sift_test', () => {
    assert.equal(getSetting(a, 'indexer'), 2);
    setSetting(a, 'seen', 2);
  });
  assert.equal(getSetting(b, 'seen'), 2);
});

test('while a change is being made nothing else can be saved, so what it has read stays true', (t) => {
  // The property itself, with no thread and no clock in it. The other
  // connection is told not to wait, so that it says at once whether it may
  // write. Begun with a savepoint, the change holds nothing while it reads:
  // the other connection's write goes through, and this fails at that line.
  const { open } = scratch(t);
  const a = open();
  const b = open();
  b.exec('PRAGMA busy_timeout = 0');
  setSetting(a, 'seen', 0);
  atomically(a, 'sift_test', () => {
    assert.equal(getSetting(a, 'seen'), 0);
    assert.throws(() => setSetting(b, 'indexer', 1), /database is locked/, 'the other connection has to wait its turn');
    setSetting(a, 'seen', 1);
  });
  setSetting(b, 'indexer', 2);
  assert.equal(getSetting(b, 'seen'), 1, 'and when the change is made, it has its turn and sees it');
});

test('all of it or none of it, and a change inside another is a part of that one', (t) => {
  const { open } = scratch(t);
  const db = open();
  setSetting(db, 'k', 'before');
  assert.throws(
    () =>
      atomically(db, 'sift_test', () => {
        setSetting(db, 'k', 'half');
        throw new Error('part of the way');
      }),
    /part of the way/
  );
  assert.equal(getSetting(db, 'k'), 'before', 'what was written before the failure is taken back');
  assert.equal(atomically(db, 'sift_test', () => 7), 7, 'and the database is left able to begin another');

  // Nested: the inner one fails and is taken back alone; the outer one decides.
  atomically(db, 'outer', () => {
    setSetting(db, 'k', 'outer');
    assert.throws(() =>
      atomically(db, 'inner', () => {
        setSetting(db, 'k', 'inner');
        throw new Error('inner');
      })
    );
    assert.equal(getSetting(db, 'k'), 'outer');
  });
  assert.equal(getSetting(db, 'k'), 'outer');
  assert.throws(() =>
    atomically(db, 'outer', () => {
      atomically(db, 'inner', () => setSetting(db, 'k', 'kept by the inner'));
      throw new Error('outer');
    })
  );
  assert.equal(getSetting(db, 'k'), 'outer', 'an inner change does not outlive the outer one that failed');
});

// What the indexer's worker does to the database: a commit, a moment of work
// of its own, another commit. The moment matters. A writer that never lets go
// starves everything else, which is a different fault from the one here, and
// not one the indexer has.
// Commits until told to stop, and counts its commits where the test can see
// them while it runs: shared[0] is "stop", shared[1] the number of commits.
const WRITER = `
const { workerData, parentPort } = require('node:worker_threads');
const { DatabaseSync } = require('node:sqlite');
const db = new DatabaseSync(workerData.file);
db.exec('PRAGMA busy_timeout = 8000');
const put = db.prepare("INSERT INTO setting(key, value) VALUES('indexer', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value");
const shared = new Int32Array(workerData.shared);
const nap = new Int32Array(new SharedArrayBuffer(4));
parentPort.postMessage('writing');
// The deadline is a backstop, far past what the test waits for.
while (Atomics.load(shared, 0) === 0 && Date.now() < workerData.until) {
  db.exec('BEGIN IMMEDIATE');
  put.run(String(Atomics.load(shared, 1)));
  db.exec('COMMIT');
  Atomics.add(shared, 1, 1);
  Atomics.wait(nap, 0, 0, 1);
}
db.close();
`;

test('a change that reads and then writes goes through while another connection keeps committing', async (t) => {
  // The writer is told to stop however the test ends, and before the scratch
  // folder is removed: a test that failed used to leave it committing, and
  // the folder it held open could not be removed on Windows.
  const shared = new Int32Array(new SharedArrayBuffer(8));
  const stop = () => Atomics.store(shared, 0, 1);
  let stopped = Promise.resolve();
  t.after(async () => {
    stop();
    await stopped;
  });
  const { file, open } = scratch(t);
  const db = open();
  setSetting(db, 'count', 0);
  // Until 1.8.0 this ran for a fixed time and then asked for 20 commits from
  // the other connection. On a busy machine it made 19, and the test failed
  // while the code was right. It now goes on until both sides have done
  // enough, which is what it needs to prove anything, up to a ceiling.
  const ENOUGH = 20;
  const writer = new Worker(WRITER, { eval: true, workerData: { file, shared: shared.buffer, until: Date.now() + 60000 } });
  stopped = once(writer, 'exit');
  const [first] = await once(writer, 'message');
  assert.equal(first, 'writing');

  // The shape of a pass: read what is recorded, then write what follows from
  // it. Begun with a savepoint, one of these in every few dozen was refused.
  let changes = 0;
  const t0 = Date.now();
  // At least as long as before (the old fault showed in one change in a few
  // dozen), and then on, while either side has not done enough yet.
  const busy = () => Date.now() - t0 < 1200 || changes < ENOUGH || Atomics.load(shared, 1) < ENOUGH;
  while (busy() && Date.now() - t0 < 30000) {
    atomically(db, 'sift_test', () => {
      const seen = getSetting(db, 'count');
      setSetting(db, 'count', seen + 1);
    });
    // And the way a moved file's tags follow it, which writes first.
    rekeyPaths(db, changes % 2 ? '/b' : '/a', changes % 2 ? '/a' : '/b');
    changes++;
  }
  // Counted before the writer is stopped: these are commits made while this
  // connection was making its changes.
  const commits = Atomics.load(shared, 1);
  stop();
  await stopped;
  assert.equal(getSetting(db, 'count'), changes, 'every one of them was made, once');
  // Both really were writing at the same time, or this proved nothing.
  assert.ok(changes >= ENOUGH, `${changes} changes were made`);
  assert.ok(commits >= ENOUGH, `the other connection committed ${commits} times`);
});
