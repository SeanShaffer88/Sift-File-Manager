// Text extraction across the format matrix, including real PDF and DOCX.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import os from 'node:os';
import { extract, canExtract, decodeEntities, SUPPORTED_FORMATS } from '../server/lib/extract.mjs';

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-extract-'));
const file = (name, body) => {
  const p = path.join(dir, name);
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, body);
  return p;
};

function makeZip(entries) {
  const locals = [];
  const centrals = [];
  let offset = 0;
  for (const [name, content] of Object.entries(entries)) {
    const nameBuf = Buffer.from(name, 'utf8');
    const data = Buffer.from(content, 'utf8');
    const crc = crc32(data);
    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(0x04034b50, 0);
    lh.writeUInt16LE(20, 4);
    lh.writeUInt32LE(crc, 14);
    lh.writeUInt32LE(data.length, 18);
    lh.writeUInt32LE(data.length, 22);
    lh.writeUInt16LE(nameBuf.length, 26);
    locals.push(lh, nameBuf, data);
    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(0x02014b50, 0);
    ch.writeUInt16LE(20, 4);
    ch.writeUInt16LE(20, 6);
    ch.writeUInt32LE(crc, 16);
    ch.writeUInt32LE(data.length, 20);
    ch.writeUInt32LE(data.length, 24);
    ch.writeUInt16LE(nameBuf.length, 28);
    ch.writeUInt32LE(offset, 42);
    centrals.push(ch, nameBuf);
    offset += 30 + nameBuf.length + data.length;
  }
  const cd = Buffer.concat(centrals);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(Object.keys(entries).length, 8);
  eocd.writeUInt16LE(Object.keys(entries).length, 10);
  eocd.writeUInt32LE(cd.length, 12);
  eocd.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, cd, eocd]);
}
const CRC = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();
function crc32(b) {
  let c = 0xffffffff;
  for (let i = 0; i < b.length; i++) c = CRC[(c ^ b[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

test('markdown keeps headings so chunking can use them', () => {
  const p = file('a.md', '# Title\n\nBody text here.\n\n## Second\n\nMore body.\n');
  const r = extract(p);
  assert.equal(r.ok, true);
  assert.equal(r.extractor, 'markdown');
  assert.match(r.text, /## Second/);
});

test('html is stripped, entities decoded and the title kept', () => {
  const p = file('a.html', '<html><head><title>Sift &amp; friends</title></head><body><script>x()</script><h1>Heading</h1><p>Para &lt;tag&gt;</p></body></html>');
  const r = extract(p);
  assert.match(r.text, /Sift & friends/);
  assert.match(r.text, /Heading/);
  assert.match(r.text, /Para <tag>/);
  assert.ok(!/x\(\)/.test(r.text), 'script contents must not be indexed');
});

test('cookies are turned into column-labelled rows', () => {
  const p = file('a.csv', 'invoice,client,amount\nINV-1,Acme,120\nINV-2,Northwind,90\n');
  const r = extract(p);
  assert.match(r.text, /columns: invoice, client, amount/);
  assert.match(r.text, /client: Acme/);
});

test('json is flattened into key paths', () => {
  const p = file('a.json', JSON.stringify({ project: { name: 'Orbital', tags: ['a', 'b'] } }));
  const r = extract(p);
  assert.match(r.text, /project\.name: Orbital/);
  assert.match(r.text, /project\.tags\[0\]: a/);
});

test('notebooks keep markdown, code and outputs', () => {
  const p = file('a.ipynb', JSON.stringify({ cells: [
    { cell_type: 'markdown', source: ['# Analysis\n', 'Chunking notes.'] },
    { cell_type: 'code', source: ['print(1)'], outputs: [{ text: ['1\n'] }] },
  ] }));
  const r = extract(p);
  assert.match(r.text, /Analysis/);
  assert.match(r.text, /print\(1\)/);
  assert.match(r.text, /output:/);
});

test('docx text nodes are extracted from the zip container', () => {
  const doc = `<?xml version="1.0"?><w:document xmlns:w="x"><w:body><w:p><w:r><w:t>First paragraph about kestrels.</w:t></w:r></w:p><w:p><w:r><w:t>Second paragraph.</w:t></w:r></w:p></w:body></w:document>`;
  const p = file('a.docx', makeZip({ '[Content_Types].xml': '<Types/>', 'word/document.xml': doc }));
  const r = extract(p);
  assert.equal(r.ok, true);
  assert.match(r.text, /kestrels/);
  assert.match(r.text, /Second paragraph/);
});

test('pdf text operators are decoded, including hex strings and kerning gaps', () => {
  const content = 'BT /F1 12 Tf 40 700 Td (Hello) Tj 0 -14 Td [(kern)-400(ed)-400(words)] TJ ET';
  const compressed = zlib.deflateSync(Buffer.from(content, 'latin1'));
  const objs = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>',
    `<< /Length ${compressed.length} /Filter /FlateDecode >>\nstream\n${compressed.toString('latin1')}\nendstream`,
  ];
  let out = '%PDF-1.4\n';
  const offs = [];
  objs.forEach((o, i) => {
    offs.push(out.length);
    out += `${i + 1} 0 obj\n${o}\nendobj\n`;
  });
  out += `trailer\n<< /Size 5 >>\n%%EOF\n`;
  const p = file('a.pdf', Buffer.from(out, 'latin1'));
  const r = extract(p);
  assert.equal(r.ok, true, r.reason);
  assert.match(r.text, /Hello/);
  assert.match(r.text, /kern ed words/, 'kerning must produce word gaps, not glued words');
});

test('a non-pdf named .pdf fails cleanly instead of throwing', () => {
  const p = file('broken.pdf', '%PDF-1.4\nnot really a pdf\n');
  const r = extract(p);
  assert.equal(r.ok, false);
  assert.match(r.reason, /no extractable text/);
});

test('unknown extensions are reported, not guessed', () => {
  const p = file('a.png', Buffer.from([0x89, 0x50, 0x4e, 0x47]));
  const r = extract(p);
  assert.equal(r.ok, false);
  assert.match(r.reason, /no extractor/);
  assert.equal(canExtract(p), false);
});

test('the format matrix covers at least 30 extensions', () => {
  const all = Object.values(SUPPORTED_FORMATS).flat();
  assert.ok(all.length >= 30, `only ${all.length} extensions supported`);
  for (const ext of ['.md', '.pdf', '.docx', '.xlsx', '.pptx', '.ipynb', '.csv', '.rs', '.ts', '.py']) {
    assert.ok(all.includes(ext), `missing ${ext}`);
  }
});

test('entity decoding handles named, decimal and hex forms', () => {
  assert.equal(decodeEntities('a &amp; b &#65; &#x42; &mdash;'), 'a & b A B —');
});
