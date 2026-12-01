// From the engine's database to a row in the native shell, on real files.
//
// Everything else that tests the metadata snapshot uses a fixture with a fixed,
// made-up root. This is the one test of the seam itself: the engine stores tags
// and folder colours under the paths of real files, the JavaScript writer puts
// those paths in a snapshot, and the Rust shell — listing the same folder off the
// real disk — has to arrive at the same spelling of each path to find them. Path
// spelling is where two programs in two languages quietly disagree (separators,
// letter case on Windows), and a disagreement here shows up as nothing at all: a
// listing with no tags on it, which looks exactly like a folder with no tags.
//
// It needs the native binary, which `npm test` does not build. Without one the
// test is skipped and says so; CI builds the binary and sets SIFT_BIN, and there
// a missing binary is a failure rather than a skip.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { openDb, ensureTag, normKey } from '../server/lib/db.mjs';
import { buildProfile } from '../tools/native-profile.mjs';

const REPO = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');

function findBinary() {
  if (process.env.SIFT_BIN) {
    // Named explicitly: it must be there. Skipping would turn a broken build
    // into a green run.
    const named = path.resolve(process.env.SIFT_BIN);
    assert.ok(fs.existsSync(named), `SIFT_BIN points at ${named}, which does not exist`);
    return named;
  }
  const exe = process.platform === 'win32' ? 'sift.exe' : 'sift';
  for (const profile of ['release', 'debug']) {
    const candidate = path.join(REPO, 'native', 'target', profile, exe);
    if (fs.existsSync(candidate)) return candidate;
  }
  return null;
}

const bin = findBinary();
const skip = bin ? false : 'the native binary is not built (cargo build in native/, or set SIFT_BIN)';

/** Run `sift DIR --profile FILE --dump` and return its rows, one string each. */
function dump(dir, profile) {
  const run = spawnSync(bin, [dir, '--profile', profile, '--dump'], { encoding: 'utf8', timeout: 60_000 });
  assert.equal(run.error, undefined, `could not run ${bin}: ${run.error}`);
  assert.equal(run.status, 0, `sift exited ${run.status}\nstdout:\n${run.stdout}\nstderr:\n${run.stderr}`);
  const lines = run.stdout.split(/\r?\n/);
  const at = lines.findIndex((l) => l.startsWith('listed in '));
  assert.ok(at >= 0, `no listing in the output:\n${run.stdout}`);
  assert.equal(lines[1], 'load: idle', run.stdout);
  return lines.slice(at + 1).filter((l) => l.length > 0);
}

/** The part of a row after its kind, size and age: the name and what follows it. */
function tail(rows, name) {
  const row = rows.find((r) => r.includes(`  ${name}`) || r.endsWith(` ${name}`));
  assert.ok(row, `no row for ${name} in:\n${rows.join('\n')}`);
  return row.slice(row.indexOf(name));
}

test('tags and folder colours from the engine database reach the native listing', { skip }, () => {
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-e2e-'));
  try {
    // A workspace on the real disk.
    const root = path.join(scratch, 'workspace');
    const acme = path.join(root, 'Clients', 'Acme');
    const other = path.join(root, 'Clients', 'Other');
    fs.mkdirSync(path.join(acme, 'Drafts'), { recursive: true });
    fs.mkdirSync(other, { recursive: true });
    fs.writeFileSync(path.join(acme, 'invoice-2026-11.md'), '# invoice\n');
    fs.writeFileSync(path.join(acme, 'statement-of-work.md'), 'sow');
    fs.writeFileSync(path.join(acme, 'notes.txt'), 'x');
    fs.writeFileSync(path.join(other, 'readme.txt'), 'y');

    // The engine's own schema, written with the statements the server uses for
    // "colour this folder" and "tag this file". The database sits beside the
    // workspace, not in it, so it is not one of the files being listed.
    const dbFile = path.join(scratch, 'sift.db');
    const db = openDb(dbFile);
    const now = Date.now();
    db.prepare('INSERT INTO folder_color(path_key,color,tint,created_at) VALUES(?,?,?,?)').run(
      normKey(acme),
      '#e0b872',
      20,
      now
    );
    const assign = db.prepare(
      'INSERT OR REPLACE INTO tag_assign(path_key,tag_id,assigned_at,portable) VALUES(?,?,?,?)'
    );
    const urgent = ensureTag(db, 'Project/Acme/Urgent', { color: '#ff6b6b' });
    const invoice = ensureTag(db, 'Project/Acme/Invoice', { color: '#6cc7a8' });
    assign.run(normKey(path.join(acme, 'invoice-2026-11.md')), urgent, now, 0);
    assign.run(normKey(path.join(acme, 'invoice-2026-11.md')), invoice, now, 0);
    assign.run(normKey(path.join(acme, 'Drafts')), urgent, now, 0);
    db.close();

    const profile = path.join(scratch, 'profile.bin');
    fs.writeFileSync(profile, buildProfile({ dbFile, dir: acme, root }));

    // Inside the coloured folder: every row inherits the colour, and the tagged
    // ones carry their tags, by leaf name, in alphabetical order.
    const inAcme = dump(acme, profile);
    assert.equal(inAcme.length, 4, inAcme.join('\n'));
    assert.match(inAcme[0], /^Folder\b/, 'folders are listed first');
    assert.equal(tail(inAcme, 'Drafts'), 'Drafts  #Urgent  (coloured)');
    assert.equal(tail(inAcme, 'invoice-2026-11.md'), 'invoice-2026-11.md  #Invoice #Urgent  (coloured)');
    assert.equal(tail(inAcme, 'notes.txt'), 'notes.txt  (coloured)');
    assert.equal(tail(inAcme, 'statement-of-work.md'), 'statement-of-work.md  (coloured)');

    // One level up: the folder that owns the rule is coloured, its sibling is not.
    const inClients = dump(path.join(root, 'Clients'), profile);
    assert.equal(tail(inClients, 'Acme'), 'Acme  (coloured)');
    assert.equal(tail(inClients, 'Other'), 'Other');

    // In the sibling: nothing leaks across.
    const inOther = dump(other, profile);
    assert.deepEqual(inOther.map((r) => r.slice(r.indexOf('readme.txt'))), ['readme.txt']);
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
});

test('a folder that does not exist is an error with a reason, not an empty listing', { skip }, () => {
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-e2e-'));
  try {
    const missing = path.join(scratch, 'not-here');
    const run = spawnSync(bin, [missing, '--dump'], { encoding: 'utf8', timeout: 60_000 });
    assert.equal(run.status, 1, `expected exit 1, got ${run.status}\n${run.stdout}\n${run.stderr}`);
    assert.equal(run.stdout, '', 'nothing is printed as if it were a listing');
    assert.match(run.stderr, /not-here/, 'the message names the folder');
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
});
