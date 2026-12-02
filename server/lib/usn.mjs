// NTFS USN journal record parser (pure, dependency-free).
//
// The parser is the deliverable: it decodes USN_RECORD_V2 and USN_RECORD_V3
// buffers (e.g. captured from FSCTL_READ_USN_JOURNAL output or a fixture)
// into plain objects. Reading the live journal needs a native/Win32 call
// that Node's built-ins do not expose, so readUsnChanges is an honest stub
// rather than a source of fabricated records.
//
// Layout (Microsoft Learn, USN_RECORD_V2 / USN_RECORD_V3):
//   V2 header: RecordLength u32, MajorVersion u16, MinorVersion u16,
//     FileReferenceNumber u64, ParentFileReferenceNumber u64, Usn i64,
//     TimeStamp i64 (FILETIME), Reason u32, SourceInfo u32, SecurityId u32,
//     FileAttributes u32, FileNameLength u16 (bytes), FileNameOffset u16,
//     FileName UTF-16LE at FileNameOffset. Fixed part: 60 bytes.
//   V3 is identical except both file references are 16 bytes (128-bit),
//     so the fixed part is 76 bytes and every later field shifts by 16.

const V2_FIXED = 60;
const V3_FIXED = 76;
const FILETIME_EPOCH_OFFSET = 116444736000000000n; // 100ns ticks 1601 -> 1970

export function filetimeToDate(filetime) {
  try {
    const ms = (BigInt(filetime) - FILETIME_EPOCH_OFFSET) / 10000n;
    const d = new Date(Number(ms));
    return Number.isNaN(d.getTime()) ? null : d;
  } catch {
    return null;
  }
}

function asBuffer(buffer) {
  if (Buffer.isBuffer(buffer)) return buffer;
  if (buffer instanceof Uint8Array) {
    return Buffer.from(buffer.buffer, buffer.byteOffset, buffer.byteLength);
  }
  throw new TypeError('USN record buffer must be a Buffer or Uint8Array');
}

function refHex(buf, offset, length) {
  // Little-endian 128-bit reference -> hex string, most significant byte first.
  let out = '';
  for (let i = length - 1; i >= 0; i--) out += buf[offset + i].toString(16).padStart(2, '0');
  return out;
}

export function parseUsnRecord(buffer, offset = 0) {
  const buf = asBuffer(buffer);
  if (!Number.isInteger(offset) || offset < 0) throw new Error('invalid USN record offset');
  if (buf.length - offset < 4) throw new Error('truncated USN record: missing record length');
  const recordLength = buf.readUInt32LE(offset);
  if (recordLength === 0) throw new Error('invalid USN record: zero record length');
  if (recordLength < 8) throw new Error('invalid USN record: record length too small');
  if (offset + recordLength > buf.length) {
    throw new Error('truncated USN record: record length exceeds buffer');
  }
  const majorVersion = buf.readUInt16LE(offset + 4);
  const minorVersion = buf.readUInt16LE(offset + 6);
  if (majorVersion !== 2 && majorVersion !== 3) {
    throw new Error(`unsupported USN record version: ${majorVersion}.${minorVersion}`);
  }
  const fixed = majorVersion === 2 ? V2_FIXED : V3_FIXED;
  if (recordLength < fixed) {
    throw new Error('truncated USN record: shorter than the fixed header');
  }

  let p = offset + 8;
  let fileReference;
  let parentFileReference;
  if (majorVersion === 2) {
    fileReference = buf.readBigUInt64LE(p); p += 8;
    parentFileReference = buf.readBigUInt64LE(p); p += 8;
  } else {
    fileReference = refHex(buf, p, 16); p += 16;
    parentFileReference = refHex(buf, p, 16); p += 16;
  }
  const usn = buf.readBigInt64LE(p); p += 8;
  const timestamp = buf.readBigInt64LE(p); p += 8; // raw FILETIME
  const reason = buf.readUInt32LE(p); p += 4;
  const sourceInfo = buf.readUInt32LE(p); p += 4;
  const securityId = buf.readUInt32LE(p); p += 4;
  const fileAttributes = buf.readUInt32LE(p); p += 4;
  const fileNameLength = buf.readUInt16LE(p); p += 2;
  const fileNameOffset = buf.readUInt16LE(p); p += 2;

  if (fileNameOffset < fixed || fileNameOffset > recordLength) {
    throw new Error('invalid USN record: file name offset out of range');
  }
  if (fileNameOffset + fileNameLength > recordLength) {
    throw new Error('truncated USN record: file name exceeds record');
  }
  const fileName = buf.toString(
    'utf16le',
    offset + fileNameOffset,
    offset + fileNameOffset + fileNameLength
  );

  return {
    recordLength,
    majorVersion,
    minorVersion,
    version: majorVersion,
    fileReference,
    parentFileReference,
    usn,
    timestamp,
    timestampDate: filetimeToDate(timestamp),
    reason,
    sourceInfo,
    securityId,
    fileAttributes,
    fileNameLength,
    fileNameOffset,
    fileName,
    name: fileName,
  };
}

export function parseUsnJournal(buffer) {
  const buf = asBuffer(buffer);
  const records = [];
  let offset = 0;
  while (offset < buf.length) {
    const remaining = buf.length - offset;
    // Journal buffers are commonly zero-padded at the tail: stop cleanly.
    let allZero = true;
    for (let i = offset; i < buf.length; i++) {
      if (buf[i] !== 0) { allZero = false; break; }
    }
    if (allZero) break;
    if (remaining < 4) throw new Error('truncated USN journal: partial record header');
    const rec = parseUsnRecord(buf, offset);
    records.push(rec);
    offset += rec.recordLength;
  }
  return records;
}

export function readUsnChanges() {
  if (process.platform !== 'win32') {
    return {
      supported: false,
      reason: 'USN journal is an NTFS/Windows feature; this platform is not win32',
      records: [],
    };
  }
  return {
    supported: false,
    reason:
      'Reading the live USN journal requires FSCTL_READ_USN_JOURNAL via a native ' +
      'Win32 call, which Node built-ins do not expose; parseUsnRecord/parseUsnJournal ' +
      'can decode any buffer such a call (or a fixture) produces.',
    records: [],
  };
}
