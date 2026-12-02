// Archives as folders.
//
// The archive reader is hand-rolled (no unpacker dependency), so these
// tests build their fixtures by hand too: a zip from createZip itself,
// and tar / tar.gz files from the small ustar writer below. Each case
// asserts the guard behaviour as well as the happy path — an archive is
// untrusted input, and its entry names doubly so.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import zlib from 'node:zlib';
import { sandbox } from './helpers.mjs';
import { createZip, extractEntry, isArchive, listArchive, readEntry } from '../server/lib/archive.mjs';

// ------------------------------------------------------------- tar writer
// Minimal ustar writer, just enough to fixture the reader: a 512-byte
// header (octal fields, checksum counted with the field as spaces), the
// body, zero padding to the block edge, and two zero blocks to close.
function tarHeader(name, size, type = '0', mtimeSec = 1_700_000_000) {
  const header = Buffer.alloc(512);
  header.write(name, 0, 100, 'utf8');
  header.write('0000644\0', 100, 8, 'ascii');
  header.write('0000000\0', 108, 8, 'ascii');
  header.write('0000000\0', 116, 8, 'ascii');
  header.write(`${size.toString(8).padStart(11, '0')}\0`, 124, 12, 'ascii');
  header.write(`${mtimeSec.toString(8).padStart(11, '0')}\0`, 136, 12, 'ascii');
  header.write('        ', 148, 8, 'ascii'); // checksum placeholder: spaces
  header.write(type, 156, 1, 'ascii');
  header.write('ustar\0', 257, 6, 'ascii');
  header.write('00', 263, 2, 'ascii');
  let sum = 0;
  for (const b of header) sum += b;
  header.write(`${sum.toString(8).padStart(6, '0')}\0 `, 148, 8, 'ascii');
  return header;
}

function buildTar(entries) {
  const chunks = [];
  for (const { name, body, type } of entries) {
    const data = body == null ? Buffer.alloc(0) : Buffer.isBuffer(body) ? body : Buffer.from(body);
    chunks.push(tarHeader(name, type === '5' ? 0 : data.length, type));
    if (type !== '5' && data.length) {
      chunks.push(data);
      const pad = (512 - (data.length % 512)) % 512;
      if (pad) chunks.push(Buffer.alloc(pad));
    }
  }
  chunks.push(Buffer.alloc(1024));
  return Buffer.concat(chunks);
}

test('createZip stores a small tree and list/read round-trip it', async () => {
  const box = await sandbox('archive-zip');
  await box.write('tree/hello.txt', 'hello archive');
  await box.write('tree/sub/nested.bin', Buffer.from([0, 1, 2, 250, 251, 252]));
  await box.write('tree/empty.txt', '');

  const zipPath = path.join(box.data, 'tree.zip');
  createZip([path.join(box.root, 'tree')], zipPath);
  assert.ok(fs.statSync(zipPath).size > 0);

  const listed = listArchive(zipPath);
  assert.equal(listed.format, 'zip');
  const byName = new Map(listed.entries.map((e) => [e.name, e]));
  assert.equal(byName.get('tree/').dir, true);
  assert.equal(byName.get('tree/sub/').dir, true);
  const hello = byName.get('tree/hello.txt');
  assert.ok(hello, 'file entry is listed');
  assert.equal(hello.dir, false);
  assert.equal(hello.size, Buffer.byteLength('hello archive'));
  assert.ok(hello.compressed_size > 0, 'deflated entry records a compressed size');
  assert.equal(typeof hello.mtime, 'number');

  assert.deepEqual(readEntry(zipPath, 'tree/hello.txt'), Buffer.from('hello archive'));
  assert.deepEqual(readEntry(zipPath, 'tree/sub/nested.bin'), Buffer.from([0, 1, 2, 250, 251, 252]));
  assert.deepEqual(readEntry(zipPath, 'tree/empty.txt'), Buffer.alloc(0));

  const out = path.join(box.data, 'out/hello.txt');
  assert.equal(extractEntry(zipPath, 'tree/hello.txt', out), out);
  assert.equal(await fsp.readFile(out, 'utf8'), 'hello archive');
  await box.cleanup();
});

test('tar listing reports names, sizes, and directory flags', async () => {
  const box = await sandbox('archive-tar');
  const tarPath = path.join(box.data, 'fixture.tar');
  await fsp.writeFile(
    tarPath,
    buildTar([
      { name: 'docs/', type: '5' },
      { name: 'docs/readme.md', body: '# Read me\n' },
      { name: 'top.txt', body: 'plain' },
    ])
  );

  const listed = listArchive(tarPath);
  assert.equal(listed.format, 'tar');
  assert.deepEqual(
    listed.entries.map((e) => e.name),
    ['docs/', 'docs/readme.md', 'top.txt']
  );
  const byName = new Map(listed.entries.map((e) => [e.name, e]));
  assert.equal(byName.get('docs/').dir, true);
  assert.equal(byName.get('docs/readme.md').dir, false);
  assert.equal(byName.get('docs/readme.md').size, Buffer.byteLength('# Read me\n'));
  assert.equal(byName.get('docs/readme.md').mtime, 1_700_000_000_000);
  assert.deepEqual(readEntry(tarPath, 'top.txt'), Buffer.from('plain'));
  await box.cleanup();
});

test('tar.gz round-trips through gzip', async () => {
  const box = await sandbox('archive-targz');
  const body = 'compressed but faithful';
  const tarPath = path.join(box.data, 'fixture.tar.gz');
  await fsp.writeFile(tarPath, zlib.gzipSync(buildTar([{ name: 'a/b.txt', body }])));

  const listed = listArchive(tarPath);
  assert.equal(listed.format, 'tar.gz');
  assert.equal(listed.entries.length, 1);
  assert.equal(listed.entries[0].name, 'a/b.txt');
  assert.deepEqual(readEntry(tarPath, 'a/b.txt'), Buffer.from(body));

  const out = path.join(box.data, 'extracted/b.txt');
  extractEntry(tarPath, 'a/b.txt', out);
  assert.equal(await fsp.readFile(out, 'utf8'), body);

  // The .tgz spelling is the same format.
  const tgzPath = path.join(box.data, 'fixture.tgz');
  await fsp.copyFile(tarPath, tgzPath);
  assert.equal(listArchive(tgzPath).format, 'tar.gz');
  await box.cleanup();
});

test('an entry with path traversal is refused, not extracted', async () => {
  const box = await sandbox('archive-traversal');
  const tarPath = path.join(box.data, 'evil.tar');
  await fsp.writeFile(tarPath, buildTar([{ name: '../evil.txt', body: 'pwned' }]));

  const dest = path.join(box.data, 'out/evil.txt');
  assert.throws(() => extractEntry(tarPath, '../evil.txt', dest), /traversal/);
  assert.throws(() => readEntry(tarPath, '../evil.txt'), /traversal/);
  await assert.rejects(fsp.access(path.join(box.data, 'evil.txt')));
  await assert.rejects(fsp.access(dest));
  await box.cleanup();
});

test('unknown formats and missing entries fail with clear errors', async () => {
  const box = await sandbox('archive-unknown');
  const notArchive = await box.write('notes.txt', 'just text');
  assert.throws(() => listArchive(notArchive), /unsupported archive format/);
  assert.throws(() => readEntry(notArchive, 'anything'), /unsupported archive format/);

  const zipPath = path.join(box.data, 'one.zip');
  await box.write('src/only.txt', 'only');
  createZip([path.join(box.root, 'src/only.txt')], zipPath);
  assert.throws(() => readEntry(zipPath, 'missing.txt'), /entry not found/);
  assert.throws(() => extractEntry(zipPath, 'missing.txt', path.join(box.data, 'x.txt')), /entry not found/);
  await box.cleanup();
});

test('isArchive recognises the supported extensions only', () => {
  assert.equal(isArchive('a.zip'), true);
  assert.equal(isArchive('a.tar'), true);
  assert.equal(isArchive('a.tar.gz'), true);
  assert.equal(isArchive('a.tgz'), true);
  assert.equal(isArchive('A.ZIP'), true);
  assert.equal(isArchive('a.txt'), false);
  assert.equal(isArchive('a.gz'), false);
  assert.equal(isArchive('zip'), false);
});
