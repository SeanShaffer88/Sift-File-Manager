// The binary profile is the contract between the engine and the native shell.
// Nothing else checks it, and a silent change here would ship a shell that shows
// wrong metadata with no test failing — so the encoding gets its own tests,
// including the mistakes that were actually made while writing it.
//
// Note on strictness: `dumpProfile` is a debugging/inspection tool and is lenient.
// The decoder that ships is `native/nodeps/core/src/profile.rs`, and *that* one rejects
// truncation, trailing bytes and unknown versions (see the Rust tests). These
// tests hold the writer to its own contract, which is the half that lives here.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { buildProfile, dumpProfile, expectText, kindOf, kindTable, KINDS } from '../tools/native-profile.mjs';
import { normKey } from '../server/lib/db.mjs';
import { sandbox } from './helpers.mjs';

const fixture = path.join('native', 'tests', 'fixtures', 'acme.bin');

/** A sandbox with a few known files, so assertions are about the encoder rather
 *  than about whatever happens to be in a temp directory. */
async function shaped(name) {
  const env = await sandbox(name);
  await env.write('alpha.md', '# alpha\n');
  await env.write('beta.rs', 'fn main() {}\n');
  await env.write('gamma.pdf', 'x'.repeat(64));
  await fs.promises.mkdir(path.join(env.root, 'Folder'), { recursive: true });
  await env.write('Folder/inner.md', 'inner\n');
  return env;
}

function profileFor(env, dir) {
  return buildProfile({ dbFile: env.dbFile, dir, root: env.root });
}

const byName = (dump, n) => dump.entries.find((e) => e.name === n);

test('round-trips through the binary encoding without losing anything', async () => {
  const env = await shaped('nat1');
  const dump = dumpProfile(profileFor(env, env.root));
  assert.equal(dump.version, 1);
  assert.equal(dump.dir, env.root, 'the directory is normalised and absolute');
  assert.equal(dump.entries.length, 4, 'three files in the root and one folder');
  for (const e of dump.entries) {
    assert.ok(e.name.length > 0);
    assert.ok(e.rel.startsWith('/'), `rel path is root-relative: ${e.rel}`);
    assert.ok(e.kind >= 1 && e.kind <= 8, 'kind is in the enum');
    assert.ok(e.mtime > 0, 'mtimes are real');
  }
  await env.cleanup();
});

test('every section is counted, so the tail is never silently dropped', async () => {
  // The first version of the writer said 5 sections while writing 6. The reader
  // stops at the count, so the directory section vanished and nothing complained.
  const env = await shaped('nat2');
  const buf = profileFor(env, env.root);
  const dump = dumpProfile(buf);
  const declared = buf.readUInt32LE(12);
  assert.equal(dump.sections.length, declared, 'header count must match what was written');
  assert.ok(dump.sections.some((s) => s.type === 6), 'the directory section must exist');
  const end = 16 + dump.sections.reduce((n, s) => n + 8 + s.len, 0);
  assert.equal(buf.length, end, 'no trailing bytes');
  await env.cleanup();
});

test('folders lead and names sort numerically, matching the shell', async () => {
  const env = await sandbox('nat3');
  fs.mkdirSync(path.join(env.root, 'file2'), { recursive: true });
  fs.mkdirSync(path.join(env.root, 'file10'), { recursive: true });
  fs.writeFileSync(path.join(env.root, 'file1.md'), 'x');
  const dump = dumpProfile(profileFor(env, env.root));
  const firstFile = dump.entries.findIndex((e) => e.kind !== KINDS.dir);
  assert.ok(dump.entries.slice(0, firstFile).every((e) => e.kind === KINDS.dir), 'folders first');
  // Folders first, then numeric order *within* each group: file2 before file10,
  // and the file last because both folders sort ahead of it.
  assert.deepEqual(
    dump.entries.map((e) => e.name).filter((n) => n.startsWith('file')),
    ['file2', 'file10', 'file1.md']
  );
  await env.cleanup();
});

test('colour rules name the ancestor that holds the colour, once', async () => {
  // Emitting one rule per entry path flattened "inherited from an ancestor" into
  // "owns this colour", which is the opposite of what the feature does.
  const env = await sandbox('nat4');
  await env.write('Deep/b.md', 'y');
  await env.write('Deep/Nested/a.md', 'x');
  // Written the way the server writes it; there is no setFolderColor() helper.
  env.db
    .prepare('INSERT INTO folder_color(path_key,color,tint,created_at) VALUES(?,?,?,?)')
    .run(normKey(path.join(env.root, 'Deep')), '#5ad3a0', 20, Date.now());
  const dump = dumpProfile(profileFor(env, path.join(env.root, 'Deep', 'Nested')));
  assert.equal(dump.colors.length, 1, 'one rule, not one per entry');
  // Compared as keys: on Windows a key is in lower case, with backslashes.
  assert.equal(normKey(dump.colors[0].key), normKey(path.join(env.root, 'Deep')), 'the rule names the coloured folder');
  assert.deepEqual(dump.colors[0].rgb, [90, 211, 160]);
  assert.equal(dump.colors[0].tint, 20);
  await env.cleanup();
});

test('sizes are exact and unknown is distinguishable from empty', async () => {
  const env = await sandbox('nat5');
  await env.write('empty.md', '');
  await env.write('some.md', 'abc');
  fs.mkdirSync(path.join(env.root, 'Dir'));
  const dump = dumpProfile(profileFor(env, env.root));
  assert.equal(byName(dump, 'empty.md').size, 0, 'an empty file is 0 bytes, which is known');
  assert.equal(byName(dump, 'some.md').size, 3);
  assert.equal(byName(dump, 'Dir').size, -1, 'directories carry -1, not 0');
  assert.equal(byName(dump, 'Dir').kind, KINDS.dir);
  await env.cleanup();
});

test('kind classification covers the documented extensions', () => {
  assert.equal(kindOf('a.md', false), KINDS.doc);
  assert.equal(kindOf('a.rs', false), KINDS.code);
  assert.equal(kindOf('a.pdf', false), KINDS.rich);
  assert.equal(kindOf('a.png', false), KINDS.image);
  assert.equal(kindOf('a.zip', false), KINDS.archive);
  assert.equal(kindOf('a.unknownext', false), KINDS.file);
  assert.equal(kindOf('anything', true), KINDS.dir, 'directory wins over extension');
});

test('hierarchical tags survive as one path, and assignments stay ids', async () => {
  const env = await sandbox('nat6');
  await env.write('a.md', 'x');
  const { ensureTag } = await import('../server/lib/db.mjs');
  // ensureTag() returns a bare id, not a row.
  const parent = ensureTag(env.db, 'Project');
  const child = ensureTag(env.db, 'Project/Client A/Urgent');
  assert.equal(typeof child, 'number');
  env.db
    .prepare('INSERT INTO tag_assign(path_key,tag_id,assigned_at) VALUES(?,?,?)')
    .run(normKey(path.join(env.root, 'a.md')), child, Date.now());
  const dump = dumpProfile(profileFor(env, env.root));
  assert.ok(dump.tags.some((t) => t.path === 'Project/Client A/Urgent'), 'nested tag is one path');
  assert.ok(dump.tags.some((t) => t.id === parent));
  const assign = dump.assigns.find((a) => a.key.endsWith('a.md'));
  assert.deepEqual(assign.ids, [child], 'assignment carries ids, not names');
  await env.cleanup();
});

test('the committed fixture still matches the expectation file', () => {
  // `npm test` regenerates nothing; it proves the checked-in binary still decodes
  // to the same listing the Rust tests assert on. If the generator changes, this
  // fails until the fixture is regenerated deliberately.
  const buf = fs.readFileSync(fixture);
  const dump = dumpProfile(buf);
  const expected = fs.readFileSync(fixture.replace(/\.bin$/, '.expect'), 'utf8');
  assert.equal(expectText(dump), expected);
});

test('an unreadable directory is an error, not an empty listing', async () => {
  // Silently emitting zero entries would make the shell show an empty folder that
  // is actually just missing — the worst possible answer.
  const env = await sandbox('nat7');
  assert.throws(
    () => buildProfile({ dbFile: env.dbFile, dir: path.join(env.root, 'nope'), root: env.root }),
    /cannot read/
  );
  await env.cleanup();
});

test('the extension table is the one the native classifier is tested against', () => {
  // Rust classifies files itself (native/nodeps/core/src/entry.rs), so the table
  // exists twice. This file is the hinge: it must equal the table here, and the
  // Rust tests require their classifier to agree with every line of it.
  const file = path.join('native', 'tests', 'fixtures', 'kinds.expect');
  assert.equal(
    fs.readFileSync(file, 'utf8'),
    kindTable(),
    `the extension table changed; run: node tools/native-profile.mjs --kinds > ${file}`
  );
  assert.ok(kindTable().split('\n').length > 60, 'the table covers every classified extension');
});
