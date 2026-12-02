// Preview classification for DirectLook (Space).
//
// DirectLook needs one question answered before it opens: *what kind of thing
// is this?* The answer decides whether the overlay shows an image, a media
// player, text, an archive listing or a plain details card. That decision is
// pure — extension plus a stat — so it lives here as an operation, and the
// route and the tests both use it without a window or a server.
import fs from 'node:fs';
import path from 'node:path';

const IMAGE = new Set(['.png', '.jpg', '.jpeg', '.gif', '.webp', '.bmp', '.svg', '.avif', '.ico']);
const VIDEO = new Set(['.mp4', '.webm', '.mkv', '.mov', '.m4v']);
const AUDIO = new Set(['.mp3', '.wav', '.ogg', '.flac', '.m4a', '.opus']);
// Text the overlay may show escaped, as-is. Deliberately the families the
// extractor already understands, plus the config shapes people preview most.
const TEXT = new Set([
  '.md', '.markdown', '.txt', '.rst', '.org', '.tex', '.log',
  '.csv', '.tsv', '.json', '.jsonl', '.ndjson',
  '.html', '.htm', '.xhtml', '.xml', '.ipynb',
  '.js', '.mjs', '.cjs', '.ts', '.tsx', '.jsx', '.rs', '.go', '.py', '.rb',
  '.java', '.kt', '.c', '.h', '.cpp', '.hpp', '.cs', '.php', '.swift',
  '.lua', '.sh', '.zsh', '.sql', '.css', '.scss',
  '.toml', '.yaml', '.yml', '.ini', '.cfg', '.conf',
]);
const ARCHIVE = new Set(['.zip', '.tar', '.tgz']);
const MEDIA_TYPE = {
  '.mp4': 'video/mp4', '.webm': 'video/webm', '.mkv': 'video/x-matroska',
  '.mov': 'video/quicktime', '.m4v': 'video/mp4',
  '.mp3': 'audio/mpeg', '.wav': 'audio/wav', '.ogg': 'audio/ogg',
  '.flac': 'audio/flac', '.m4a': 'audio/mp4', '.opus': 'audio/opus',
};

/** The DirectLook kind for a file name: image | video | audio | text | archive | other. */
export function previewKind(name) {
  const lower = String(name).toLowerCase();
  if (lower.endsWith('.tar.gz')) return 'archive';
  const ext = path.extname(lower);
  if (IMAGE.has(ext)) return 'image';
  if (VIDEO.has(ext)) return 'video';
  if (AUDIO.has(ext)) return 'audio';
  if (ARCHIVE.has(ext)) return 'archive';
  if (TEXT.has(ext)) return 'text';
  return 'other';
}

export function mediaTypeFor(name) {
  return MEDIA_TYPE[path.extname(String(name).toLowerCase())] || null;
}

/**
 * Everything the overlay needs before it renders: the kind, the size, and —
 * for media — the type the raw-media route should serve. One stat, nothing
 * heavier: content itself is fetched by the routes the overlay already uses
 * (/api/file for text, /api/archive for listings, /api/media for bytes).
 */
export async function previewInfo(absPath) {
  const st = await fs.promises.stat(absPath);
  const name = path.basename(absPath);
  const kind = st.isDirectory() ? 'folder' : previewKind(name);
  return {
    name,
    kind,
    is_dir: st.isDirectory(),
    size: st.size,
    mtime: Math.round(st.mtimeMs),
    ext: path.extname(name).toLowerCase(),
    media_type: kind === 'video' || kind === 'audio' ? mediaTypeFor(name) : null,
  };
}
