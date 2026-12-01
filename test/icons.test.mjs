// The icon set is easy to break silently: a wrong-size PNG in the .ico still
// opens, a manifest entry pointing at a missing file still parses, and a favicon
// link with the wrong dimensions is only noticed when Windows picks the blurry one.
// So these tests read the actual bytes rather than trusting the filenames.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const ASSETS = 'assets';
const SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256, 512];
const PUBlIC = 'public';

/** Width/height from a PNG's IHDR, plus whether it has an alpha channel. */
function readPng(file) {
  const b = fs.readFileSync(file);
  assert.deepEqual(
    [...b.subarray(0, 8)],
    [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a],
    `${file} is not a PNG`
  );
  assert.equal(b.subarray(12, 16).toString('ascii'), 'IHDR', `${file} has no IHDR first`);
  return {
    width: b.readUInt32BE(16),
    height: b.readUInt32BE(20),
    bitDepth: b[24],
    colorType: b[25], // 6 = RGBA
    bytes: b.length,
  };
}

/** The (width, height) pairs an .ico carries. */
function readIco(file) {
  const b = fs.readFileSync(file);
  assert.equal(b.readUInt16LE(0), 0, 'reserved');
  assert.equal(b.readUInt16LE(2), 1, 'type 1 = icon');
  const count = b.readUInt16LE(4);
  const entries = [];
  for (let i = 0; i < count; i++) {
    const off = 6 + i * 16;
    // 0 means 256 in the directory entry.
    const w = b[off] === 0 ? 256 : b[off];
    const h = b[off + 1] === 0 ? 256 : b[off + 1];
    const size = b.readUInt32LE(off + 8);
    const dataOff = b.readUInt32LE(off + 12);
    const isPng = b.subarray(dataOff, dataOff + 8).toString('hex') === '89504e470d0a1a0a';
    entries.push({ w, h, size, dataOff, isPng });
  }
  return { count, entries, bytes: b.length };
}

test('the icon set covers every size Windows and the browser ask for', () => {
  for (const s of SIZES) {
    const p = path.join(ASSETS, `icon-${s}.png`);
    assert.ok(fs.existsSync(p), `missing ${p}`);
    const { width, height } = readPng(p);
    assert.equal(width, s, `${p} is ${width}px wide, not ${s}`);
    assert.equal(height, s, `${p} is not square`);
  }
  const master = readPng(path.join(ASSETS, 'sift-icon-1024.png'));
  assert.equal(master.width, 1024);
  assert.equal(master.height, 1024);
});

test('icons keep an alpha channel, so they sit on any wallpaper', () => {
  // Color type 6 is RGBA and 3 is a palette with an alpha table; both carry
  // transparency. Types 0 and 2 do not. Flattening on export is the usual
  // accident, and the result is a blue square on every desktop that is not blue.
  const TRANSPARENT = new Set([3, 4, 6]);
  for (const f of ['sift-icon-1024.png', ...SIZES.map((s) => `icon-${s}.png`)]) {
    const png = readPng(path.join(ASSETS, f));
    assert.ok(TRANSPARENT.has(png.colorType), `${f} has no alpha (color type ${png.colorType})`);
  }
  // The touch icon is deliberately opaque: iOS composites it onto its own
  // background and transparent corners look like a rendering fault there.
  const touch = readPng(path.join(ASSETS, 'apple-touch-180.png'));
  assert.equal(touch.colorType, 2, 'the apple-touch icon should be flattened RGB');
  assert.equal(touch.width, 180);
});

test('the .ico carries the sizes Explorer actually picks from', () => {
  const { count, entries } = readIco(path.join(ASSETS, 'sift.ico'));
  const sizes = entries.map((e) => e.w);
  // 16 for the title bar, 32 for the desktop, 48 for medium icons, 256 for Jumbo.
  for (const needed of [16, 32, 48, 256]) {
    assert.ok(sizes.includes(needed), `sift.ico has no ${needed}px image (has ${sizes.join(',')})`);
  }
  assert.equal(count, sizes.length);
  assert.ok(
    entries.every((e) => e.w === e.h),
    'every ico entry is square'
  );
  assert.ok(count >= 6, 'a single-size ico looks bad in at least one Windows view');
});

test('the web manifest references files that exist, at the sizes they claim', () => {
  const m = JSON.parse(fs.readFileSync(path.join(PUBlIC, 'manifest.webmanifest'), 'utf8'));
  assert.equal(m.short_name, 'Sift');
  assert.equal(m.display, 'standalone');
  assert.ok(m.icons.length >= 8);
  for (const icon of m.icons) {
    const file = path.join(ASSETS, path.basename(icon.src));
    assert.ok(fs.existsSync(file), `manifest points at a missing file: ${icon.src}`);
    const [w, h] = icon.sizes.split('x').map(Number);
    const png = readPng(file);
    assert.equal(png.width, w, `${icon.src} claims ${w}px but is ${png.width}`);
    assert.equal(png.height, h);
  }
  // A maskable icon needs padding the OS can crop into; these are "any" only, and
  // saying otherwise would make Android crop the artwork's border off.
  assert.ok(
    m.icons.every((i) => (i.purpose ?? 'any') === 'any'),
    'do not claim maskable without safe-zone padding'
  );
});

test('index.html links every declared icon size', () => {
  const html = fs.readFileSync(path.join(PUBlIC, 'index.html'), 'utf8');
  for (const s of [16, 32, 48, 256, 512]) {
    assert.match(
      html,
      new RegExp(`rel="icon"[^>]*sizes="${s}x${s}"`),
      `index.html has no ${s}x${s} favicon link`
    );
  }
  assert.match(html, /rel="favicon\.ico"|rel="icon" type="image\/x-icon"/, 'no .ico fallback');
  assert.match(html, /rel="manifest"/, 'no web manifest link');
  // Older browsers read the first icon they understand, so a 32px PNG must be
  // inlined too — the page has to work when opened straight from disk.
  assert.match(html, /rel="icon" href="data:image\/png;base64,/, 'no inlined fallback icon');
});

test('the native shell reads the one icon set rather than a copy', () => {
  // One set of bytes, three consumers. This used to assert that two .ico files
  // matched; now the build points at assets/sift.ico directly, so the check is that
  // nothing reintroduces a second copy that can drift.
  const stray = path.join('native', 'res', 'icon.ico');
  assert.equal(
    fs.existsSync(stray),
    false,
    'native/res/icon.ico is back: the build should read assets/sift.ico instead'
  );

  const build = fs.readFileSync(path.join('native', 'build.rs'), 'utf8');
  assert.match(build, /assets\/sift\.ico/, 'build.rs no longer reads the shipped .ico');

  // The window's own icon (title bar, Alt-Tab) is embedded by the entry point.
  // The root crate is a binary now, so this lives in main.rs rather than lib.rs.
  const main = fs.readFileSync(path.join('native', 'src', 'main.rs'), 'utf8');
  assert.match(main, /include_bytes!\("\.\.\/\.\.\/assets\/icon-256\.png"\)/);

  // The hand-written .rc files described the resources a second time and had
  // already drifted (one named an icon.ico that does not exist). build.rs and the
  // resgen tests are the description now; a second one must not come back.
  for (const stale of ['sift.rc', 'version.rc2']) {
    assert.equal(
      fs.existsSync(path.join('native', 'res', stale)),
      false,
      `native/res/${stale} is back: the build does not read it, so it can only drift`
    );
  }
});
