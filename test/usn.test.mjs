// USN parser: synthetic V2/V3 records, journal walking, truncation errors.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseUsnRecord, parseUsnJournal, readUsnChanges } from '../server/lib/usn.mjs';

const FILETIME = 133500000000000000n; // a valid FILETIME tick count

function buildRecord({ version = 2, name = 'report.txt', reason = 0x100, usn = 4242n } = {}) {
  const nameBuf = Buffer.from(name, 'utf16le');
  const fixed = version === 2 ? 60 : 76;
  const recordLength = fixed + nameBuf.length;
  const buf = Buffer.alloc(recordLength);
  buf.writeUInt32LE(recordLength, 0);
  buf.writeUInt16LE(version, 4);
  buf.writeUInt16LE(0, 6);
  let p = 8;
  if (version === 2) {
    buf.writeBigUInt64LE(0x1122334455667788n, p); p += 8;
    buf.writeBigUInt64LE(0x99aabbccddeeff00n, p); p += 8;
  } else {
    // 128-bit references: low u64 then high u64 (little-endian bytes).
    buf.writeBigUInt64LE(0x0102030405060708n, p); p += 8;
    buf.writeBigUInt64LE(0x1112131415161718n, p); p += 8;
    buf.writeBigUInt64LE(0x2122232425262728n, p); p += 8;
    buf.writeBigUInt64LE(0x3132333435363738n, p); p += 8;
  }
  buf.writeBigInt64LE(usn, p); p += 8;
  buf.writeBigInt64LE(FILETIME, p); p += 8;
  buf.writeUInt32LE(reason, p); p += 4;
  buf.writeUInt32LE(0, p); p += 4; // SourceInfo
  buf.writeUInt32LE(0, p); p += 4; // SecurityId
  buf.writeUInt32LE(0x20, p); p += 4; // FileAttributes: ARCHIVE
  buf.writeUInt16LE(nameBuf.length, p); p += 2;
  buf.writeUInt16LE(fixed, p); p += 2;
  nameBuf.copy(buf, fixed);
  return buf;
}

test('parses a synthetic USN_RECORD_V2 including the UTF-16 name', () => {
  const rec = parseUsnRecord(buildRecord({ version: 2, name: 'résumé-2026.txt' }));
  assert.equal(rec.majorVersion, 2);
  assert.equal(rec.minorVersion, 0);
  assert.equal(rec.fileReference, 0x1122334455667788n);
  assert.equal(rec.parentFileReference, 0x99aabbccddeeff00n);
  assert.equal(rec.usn, 4242n);
  assert.equal(rec.timestamp, FILETIME);
  assert.ok(rec.timestampDate instanceof Date);
  assert.equal(rec.reason, 0x100);
  assert.equal(rec.fileAttributes, 0x20);
  assert.equal(rec.fileName, 'résumé-2026.txt');
  assert.equal(rec.fileNameLength, Buffer.byteLength('résumé-2026.txt', 'utf16le'));
  assert.equal(rec.fileNameOffset, 60);
});

test('parses a synthetic USN_RECORD_V3 with 128-bit references', () => {
  const rec = parseUsnRecord(buildRecord({ version: 3, name: 'folder' }));
  assert.equal(rec.majorVersion, 3);
  assert.equal(rec.fileName, 'folder');
  assert.equal(rec.fileNameOffset, 76);
  assert.equal(typeof rec.fileReference, 'string');
  assert.equal(rec.fileReference.length, 32);
  assert.ok(rec.fileReference.endsWith('0102030405060708'.padStart(16, '0')) || rec.fileReference.includes('0708'));
  assert.equal(typeof rec.parentFileReference, 'string');
  assert.equal(rec.parentFileReference.length, 32);
});

test('parses a journal buffer of concatenated records and honours offsets', () => {
  const a = buildRecord({ version: 2, name: 'a.txt', usn: 1n });
  const b = buildRecord({ version: 3, name: 'b.txt', usn: 2n });
  const journal = Buffer.concat([a, b, Buffer.alloc(16)]); // zero-padded tail
  const records = parseUsnJournal(journal);
  assert.equal(records.length, 2);
  assert.equal(records[0].fileName, 'a.txt');
  assert.equal(records[1].fileName, 'b.txt');
  const second = parseUsnRecord(journal, a.length);
  assert.equal(second.fileName, 'b.txt');
});

test('truncated or invalid records throw', () => {
  const good = buildRecord({ version: 2 });
  assert.throws(() => parseUsnRecord(good.subarray(0, 20)), /truncated/);
  assert.throws(() => parseUsnRecord(Buffer.alloc(3)), /truncated/);
  assert.throws(() => parseUsnRecord(Buffer.alloc(0)), /truncated/);
  const badVersion = buildRecord({ version: 2 });
  badVersion.writeUInt16LE(9, 4);
  assert.throws(() => parseUsnRecord(badVersion), /unsupported/);
  const zeroLen = Buffer.alloc(16);
  assert.throws(() => parseUsnRecord(zeroLen), /zero record length/);
});

test('readUsnChanges is an honest stub, never fabricated records', () => {
  const out = readUsnChanges();
  assert.equal(out.supported, false);
  assert.ok(typeof out.reason === 'string' && out.reason.length > 0);
  assert.deepEqual(out.records, []);
});
