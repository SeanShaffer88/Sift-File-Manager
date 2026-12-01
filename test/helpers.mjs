// Shared test scaffolding: an isolated root + data directory per test file, so
// tests never touch the demo workspace or each other's state.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { openDb } from '../server/lib/db.mjs';

export async function sandbox(name) {
  const base = await fsp.mkdtemp(path.join(os.tmpdir(), `sift-${name}-`));
  const root = path.join(base, 'root');
  const data = path.join(base, 'data');
  await fsp.mkdir(root, { recursive: true });
  await fsp.mkdir(data, { recursive: true });
  return {
    base,
    root,
    data,
    dbFile: path.join(data, 'sift.db'),
    db: openDb(path.join(data, 'sift.db')),
    async write(rel, body = 'hello') {
      const full = path.join(root, rel);
      await fsp.mkdir(path.dirname(full), { recursive: true });
      await fsp.writeFile(full, body);
      return full;
    },
    async cleanup() {
      try {
        this.db.close();
      } catch {
        /* noop */
      }
      await fsp.rm(base, { recursive: true, force: true });
    },
  };
}

export function tmpFile(name) {
  return path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'sift-f-')), name);
}
