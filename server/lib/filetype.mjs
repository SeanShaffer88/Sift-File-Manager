// What a file is, from its first bytes, and whether its name agrees.
//
// A file's extension is what it says it is; its first bytes are, for most
// formats, what it is. A picture renamed .pdf, a program renamed .txt, a
// document saved with the wrong extension: this is how they are told apart.
// Read-only: nothing here writes to a file, and nothing here changes a file's
// first bytes ("setting a signature" would damage the file, and is not done).
//
// Pure over a buffer, so it can be tested without files.

/** Bytes read from the start of a file to decide. Enough for tar's header at 257. */
export const SNIFF_BYTES = 512;

const ascii = (buf, at, s) => buf.length >= at + s.length && buf.toString('latin1', at, at + s.length) === s;
const bytes = (buf, at, list) => buf.length >= at + list.length && list.every((b, i) => buf[at + i] === b);

// Ordered: more specific first. `exts` are the extensions a file of this kind
// may honestly have; the first is the one to suggest.
const SIGNATURES = [
  { id: 'png', label: 'PNG image', exts: ['png'], test: (b) => bytes(b, 0, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) },
  { id: 'jpeg', label: 'JPEG image', exts: ['jpg', 'jpeg', 'jfif'], test: (b) => bytes(b, 0, [0xff, 0xd8, 0xff]) },
  { id: 'gif', label: 'GIF image', exts: ['gif'], test: (b) => ascii(b, 0, 'GIF87a') || ascii(b, 0, 'GIF89a') },
  { id: 'webp', label: 'WebP image', exts: ['webp'], test: (b) => ascii(b, 0, 'RIFF') && ascii(b, 8, 'WEBP') },
  { id: 'wav', label: 'WAV audio', exts: ['wav'], test: (b) => ascii(b, 0, 'RIFF') && ascii(b, 8, 'WAVE') },
  { id: 'avi', label: 'AVI video', exts: ['avi'], test: (b) => ascii(b, 0, 'RIFF') && ascii(b, 8, 'AVI ') },
  { id: 'bmp', label: 'BMP image', exts: ['bmp', 'dib'], test: (b) => ascii(b, 0, 'BM') && b.length >= 14 },
  { id: 'ico', label: 'Windows icon', exts: ['ico'], test: (b) => bytes(b, 0, [0, 0, 1, 0]) && b.length > 6 && b[4] > 0 },
  { id: 'tiff', label: 'TIFF image', exts: ['tif', 'tiff'], test: (b) => bytes(b, 0, [0x49, 0x49, 0x2a, 0x00]) || bytes(b, 0, [0x4d, 0x4d, 0x00, 0x2a]) },
  { id: 'psd', label: 'Photoshop document', exts: ['psd'], test: (b) => ascii(b, 0, '8BPS') },
  { id: 'pdf', label: 'PDF document', exts: ['pdf'], test: (b) => ascii(b, 0, '%PDF-') },
  { id: 'heic', label: 'HEIC image', exts: ['heic', 'heif'], test: (b) => ascii(b, 4, 'ftyp') && /^(heic|heix|mif1|msf1)/.test(b.toString('latin1', 8, 12)) },
  { id: 'avif', label: 'AVIF image', exts: ['avif'], test: (b) => ascii(b, 4, 'ftyp') && /^avi[fs]/.test(b.toString('latin1', 8, 12)) },
  { id: 'mov', label: 'QuickTime video', exts: ['mov'], test: (b) => ascii(b, 4, 'ftyp') && b.toString('latin1', 8, 12) === 'qt  ' },
  { id: 'm4a', label: 'MPEG-4 audio', exts: ['m4a', 'm4b'], test: (b) => ascii(b, 4, 'ftyp') && /^M4[AB]/.test(b.toString('latin1', 8, 12)) },
  { id: 'mp4', label: 'MPEG-4 video', exts: ['mp4', 'm4v', '3gp'], test: (b) => ascii(b, 4, 'ftyp') },
  { id: 'mkv', label: 'Matroska / WebM video', exts: ['mkv', 'webm'], test: (b) => bytes(b, 0, [0x1a, 0x45, 0xdf, 0xa3]) },
  { id: 'mp3', label: 'MP3 audio', exts: ['mp3'], test: (b) => ascii(b, 0, 'ID3') || (b[0] === 0xff && (b[1] & 0xe0) === 0xe0 && b[1] !== 0xff) },
  { id: 'flac', label: 'FLAC audio', exts: ['flac'], test: (b) => ascii(b, 0, 'fLaC') },
  { id: 'ogg', label: 'Ogg audio or video', exts: ['ogg', 'oga', 'ogv', 'opus'], test: (b) => ascii(b, 0, 'OggS') },
  { id: 'gz', label: 'gzip archive', exts: ['gz', 'tgz'], test: (b) => bytes(b, 0, [0x1f, 0x8b]) },
  { id: 'bz2', label: 'bzip2 archive', exts: ['bz2'], test: (b) => ascii(b, 0, 'BZh') },
  { id: 'xz', label: 'xz archive', exts: ['xz'], test: (b) => bytes(b, 0, [0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00]) },
  { id: 'zst', label: 'Zstandard archive', exts: ['zst'], test: (b) => bytes(b, 0, [0x28, 0xb5, 0x2f, 0xfd]) },
  { id: '7z', label: '7-Zip archive', exts: ['7z'], test: (b) => bytes(b, 0, [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]) },
  { id: 'rar', label: 'RAR archive', exts: ['rar'], test: (b) => ascii(b, 0, 'Rar!\x1a\x07') },
  { id: 'tar', label: 'tar archive', exts: ['tar'], test: (b) => ascii(b, 257, 'ustar') },
  { id: 'sqlite', label: 'SQLite database', exts: ['sqlite', 'sqlite3', 'db3', 'db'], test: (b) => ascii(b, 0, 'SQLite format 3\x00') },
  { id: 'exe', label: 'Windows program or library', exts: ['exe', 'dll', 'sys', 'scr', 'cpl', 'ocx', 'efi', 'mui'], test: (b) => ascii(b, 0, 'MZ') },
  { id: 'elf', label: 'Linux program or library', exts: ['', 'so', 'o', 'elf'], test: (b) => bytes(b, 0, [0x7f, 0x45, 0x4c, 0x46]) },
  { id: 'macho', label: 'macOS program', exts: ['', 'dylib'], test: (b) => bytes(b, 0, [0xcf, 0xfa, 0xed, 0xfe]) || bytes(b, 0, [0xce, 0xfa, 0xed, 0xfe]) },
  // The same four bytes begin a Java class and a universal macOS program.
  { id: 'cafebabe', label: 'Java class or universal macOS program', exts: ['class', '', 'dylib'], test: (b) => bytes(b, 0, [0xca, 0xfe, 0xba, 0xbe]) },
  { id: 'wasm', label: 'WebAssembly module', exts: ['wasm'], test: (b) => bytes(b, 0, [0x00, 0x61, 0x73, 0x6d]) },
  { id: 'woff', label: 'WOFF font', exts: ['woff'], test: (b) => ascii(b, 0, 'wOFF') },
  { id: 'woff2', label: 'WOFF2 font', exts: ['woff2'], test: (b) => ascii(b, 0, 'wOF2') },
  { id: 'ttf', label: 'TrueType font', exts: ['ttf', 'ttc'], test: (b) => bytes(b, 0, [0x00, 0x01, 0x00, 0x00, 0x00]) },
  { id: 'otf', label: 'OpenType font', exts: ['otf'], test: (b) => ascii(b, 0, 'OTTO') },
  { id: 'lnk', label: 'Windows shortcut', exts: ['lnk'], test: (b) => bytes(b, 0, [0x4c, 0x00, 0x00, 0x00, 0x01, 0x14, 0x02, 0x00]) },
  { id: 'ole', label: 'Office 97–2003 document', exts: ['doc', 'xls', 'ppt', 'msi', 'msg', 'db'], test: (b) => bytes(b, 0, [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) },
];

// A ZIP container: what is inside decides what the file is.
const ZIP_KINDS = [
  { id: 'docx', label: 'Word document', exts: ['docx', 'docm', 'dotx'], hint: 'word/' },
  { id: 'xlsx', label: 'Excel workbook', exts: ['xlsx', 'xlsm', 'xltx'], hint: 'xl/' },
  { id: 'pptx', label: 'PowerPoint presentation', exts: ['pptx', 'pptm', 'potx'], hint: 'ppt/' },
  { id: 'epub', label: 'EPUB book', exts: ['epub'], hint: 'mimetypeapplication/epub+zip' },
  { id: 'odf', label: 'OpenDocument file', exts: ['odt', 'ods', 'odp', 'odg'], hint: 'mimetypeapplication/vnd.oasis.opendocument' },
  { id: 'jar', label: 'Java archive', exts: ['jar', 'war', 'apk'], hint: 'META-INF/' },
];
const ZIP_DEFAULT = { id: 'zip', label: 'ZIP archive', exts: ['zip', 'zipx', 'nupkg', 'vsix', 'xpi', 'whl', 'cbz', 'kmz', 'appx', 'msix', 'ipa', 'sketch', 'xps', 'oxps'] };

function zipKind(b) {
  if (!(ascii(b, 0, 'PK\x03\x04') || ascii(b, 0, 'PK\x05\x06'))) return null;
  // The first entry's name sits at 30 in its local header; Office puts
  // [Content_Types].xml first, so the rest of the first 512 bytes is read too.
  const head = b.toString('latin1');
  for (const k of ZIP_KINDS) if (head.includes(k.hint)) return k;
  if (head.includes('[Content_Types].xml')) return { id: 'ooxml', label: 'Office document', exts: ['docx', 'xlsx', 'pptx', 'vsdx'] };
  return ZIP_DEFAULT;
}

/** Text, by the look of it: no NUL, mostly printable, or a UTF-8/16 mark. */
function textKind(b) {
  if (!b.length) return { id: 'empty', label: 'Empty file', exts: null };
  if (bytes(b, 0, [0xef, 0xbb, 0xbf])) return { id: 'text', label: 'Text (UTF-8 with a byte-order mark)', exts: null };
  if (bytes(b, 0, [0xff, 0xfe]) || bytes(b, 0, [0xfe, 0xff])) return { id: 'text', label: 'Text (UTF-16)', exts: null };
  let odd = 0;
  for (const c of b) {
    if (c === 0) return null;
    if (c < 0x09 || (c > 0x0d && c < 0x20 && c !== 0x1b)) odd++;
  }
  if (odd / b.length > 0.05) return null;
  const s = b.toString('utf8').trimStart();
  if (/^<\?xml/i.test(s)) return { id: 'xml', label: 'XML', exts: null };
  if (/^<svg[\s>]/i.test(s) || (/^<\?xml/i.test(s) && /<svg[\s>]/i.test(s))) return { id: 'svg', label: 'SVG image', exts: ['svg'] };
  if (/^<!doctype html|^<html[\s>]/i.test(s)) return { id: 'html', label: 'HTML page', exts: ['html', 'htm', 'xhtml'] };
  if (/^#!/.test(s)) return { id: 'script', label: 'Script', exts: null };
  if (/^[{[]/.test(s)) return { id: 'json', label: 'JSON, by the look of it', exts: null };
  return { id: 'text', label: 'Text', exts: null };
}

/**
 * What the first bytes say a file is, and whether its name agrees.
 * @param {Buffer|Uint8Array} head the first SNIFF_BYTES (or fewer) bytes
 * @param {string} name the file's name
 * @returns {{ id, label, exts: string[] | null, ext: string, agrees: boolean | null, suggest: string | null }}
 * `agrees` is null when the bytes cannot say (text, or an unknown format).
 */
export function detectType(head, name = '') {
  const b = Buffer.isBuffer(head) ? head : Buffer.from(head);
  const ext = String(name).includes('.') ? String(name).slice(String(name).lastIndexOf('.') + 1).toLowerCase() : '';
  const found = zipKind(b) || SIGNATURES.find((s) => s.test(b)) || textKind(b) || { id: 'unknown', label: 'Unknown (binary)', exts: null };
  // A .tar.gz is a gzip file, and says so; .svg is text and SVG both.
  let agrees = null;
  if (found.exts) agrees = found.exts.includes(ext) || (found.id === 'gz' && /\.tar\.gz$/i.test(name));
  // Every OOXML file is also a ZIP: calling an .xlsx a .zip is not a lie.
  if (agrees === false && ext === 'zip' && ['docx', 'xlsx', 'pptx', 'ooxml', 'epub', 'odf', 'jar'].includes(found.id)) agrees = true;
  // The other way round: named as a format that has a signature, and not
  // starting with it ("invoice.pdf" that is text, or nothing known at all).
  let expected = null;
  // Some extensions are worn by more than one format: they claim none.
  const AMBIGUOUS = new Set(['db', 'bin', 'dat']);
  if (agrees !== false && ext && b.length && !AMBIGUOUS.has(ext)) {
    const claimed = SIGNATURES.find((s) => s.exts.includes(ext) && s.exts[0] !== '') || ZIP_KINDS.find((k) => k.exts.includes(ext)) || (ZIP_DEFAULT.exts.includes(ext) ? ZIP_DEFAULT : null);
    const same = claimed && (claimed.id === found.id || (claimed === ZIP_DEFAULT && zipKind(b)) || (ZIP_KINDS.includes(claimed) && zipKind(b)));
    if (claimed && !same && !(claimed.id === 'mp3' && found.id === 'unknown')) {
      agrees = false;
      expected = claimed.label;
    }
  }
  return {
    id: found.id,
    label: found.label,
    exts: found.exts ? [...found.exts] : null,
    ext,
    agrees,
    expected,
    suggest: agrees === false && found.exts?.[0] ? found.exts[0] : null,
  };
}
