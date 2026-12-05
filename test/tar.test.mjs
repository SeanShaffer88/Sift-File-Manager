// Making tar archives: Sift reads back what it writes, long names included,
// a tar program that is not Sift reads it too, and nothing is written over.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { createTar, archiveKindOf, listArchive, readEntry } from '../server/lib/archive.mjs';

function tree() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-tar-'));
  const src = path.join(dir, 'Project');
  const long = `${'a-rather-long-folder-name-'.repeat(3)}x`;
  fs.mkdirSync(path.join(src, long, 'inner'), { recursive: true });
  fs.writeFileSync(path.join(src, 'readme.md'), '# Hello\n');
  fs.writeFileSync(path.join(src, long, 'inner', 'notes with spaces.txt'), 'deep words');
  fs.writeFileSync(path.join(src, 'data.bin'), Buffer.from(Array.from({ length: 70_000 }, (_, i) => i & 0xff)));
  return { dir, src, long };
}

test('the name says which archive', () => {
  assert.equal(archiveKindOf('a.zip'), 'zip');
  assert.equal(archiveKindOf('a.TAR'), 'tar');
  assert.equal(archiveKindOf('a.tar.gz'), 'tar.gz');
  assert.equal(archiveKindOf('a.tgz'), 'tar.gz');
  assert.equal(archiveKindOf('a.7z'), null);
});

for (const gzip of [false, true]) {
  test(`a ${gzip ? 'gzipped ' : ''}tar holds the folder whole, long names and bytes alike`, (t) => {
    const { dir, src, long } = tree();
    t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
    const out = path.join(dir, gzip ? 'project.tar.gz' : 'project.tar');
    createTar([src], out, { gzip });
    const names = listArchive(out).entries.map((e) => e.name).sort();
    const deep = `Project/${long}/inner/notes with spaces.txt`;
    assert.ok(deep.length > 100, 'a name past the header');
    assert.ok(names.includes(deep), names.join('\n'));
    assert.ok(names.includes('Project/readme.md'));
    assert.equal(readEntry(out, deep).toString('utf8'), 'deep words');
    assert.deepEqual(readEntry(out, 'Project/data.bin'), fs.readFileSync(path.join(src, 'data.bin')));
    assert.throws(() => createTar([src], out, { gzip }), /EEXIST/, 'never written over');
  });
}

// Windows' own tar.exe (bsdtar), not a GNU tar that may be first on the PATH
// and reads "C:" as a host name.
const WIN_TAR = path.join(process.env.SystemRoot || 'C:/Windows', 'System32', 'tar.exe');
const TAR = process.platform === 'win32' && fs.existsSync(WIN_TAR) ? WIN_TAR : 'tar';

test('a tar program that is not Sift reads it', (t) => {
  let tarOk = true;
  try {
    execFileSync(TAR, ['--version'], { stdio: 'ignore' });
  } catch {
    tarOk = false;
  }
  if (!tarOk) return t.skip('no tar program here');
  const { dir, src, long } = tree();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const out = path.join(dir, 'project.tar.gz');
  createTar([src], out, { gzip: true });
  const listed = execFileSync(TAR, ['-tzf', out], { encoding: 'utf8' }).split(/\r?\n/).filter(Boolean);
  assert.ok(listed.some((n) => n === `Project/${long}/inner/notes with spaces.txt`), listed.join('\n'));
  const into = path.join(dir, 'out');
  fs.mkdirSync(into);
  execFileSync(TAR, ['-xzf', out, '-C', into]);
  assert.equal(fs.readFileSync(path.join(into, 'Project', long, 'inner', 'notes with spaces.txt'), 'utf8'), 'deep words');
  assert.deepEqual(fs.readFileSync(path.join(into, 'Project', 'data.bin')), fs.readFileSync(path.join(src, 'data.bin')));
});
