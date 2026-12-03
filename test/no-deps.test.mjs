// "No dependencies. Node 22 built-ins only." The README's second sentence, as
// a test.
//
// The native shell has had this checked since it began
// (.github/scripts/check-no-deps.ps1). The engine had it as a habit. A habit
// like this one ends quietly, with one small package that "only" parses
// something, so it is now a rule: nothing is declared, and nothing is imported
// that is not Node's own or a file in this repository.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function sources(dir, out = []) {
  for (const e of fs.readdirSync(path.join(REPO, dir), { withFileTypes: true })) {
    const rel = path.join(dir, e.name);
    if (e.isDirectory()) sources(rel, out);
    else if (/\.(mjs|js)$/.test(e.name)) out.push(rel);
  }
  return out;
}

test('package.json declares no dependency of any kind', () => {
  const pkg = JSON.parse(fs.readFileSync(path.join(REPO, 'package.json'), 'utf8'));
  for (const field of ['dependencies', 'devDependencies', 'optionalDependencies', 'peerDependencies', 'bundledDependencies']) {
    assert.equal(pkg[field], undefined, `package.json has ${field}`);
  }
  assert.equal(fs.existsSync(path.join(REPO, 'package-lock.json')), false, 'there is nothing to lock');
});

test('every import is of Node itself or of a file in this repository', () => {
  const files = ['server', 'public/js', 'tools', 'test'].flatMap((d) => sources(d));
  assert.ok(files.length > 40, 'the sources were found');
  const foreign = [];
  for (const file of files) {
    const text = fs.readFileSync(path.join(REPO, file), 'utf8');
    // Static imports and re-exports, wherever in the file they are written.
    for (const m of text.matchAll(/^\s*(?:import|export)\s[^'"`;]*?from\s+['"]([^'"]+)['"]/gm)) {
      const from = m[1];
      if (!from.startsWith('node:') && !from.startsWith('.') && !from.startsWith('/')) foreign.push(`${file}: ${from}`);
    }
    for (const m of text.matchAll(/^\s*import\s+['"]([^'"]+)['"]/gm)) {
      const from = m[1];
      if (!from.startsWith('node:') && !from.startsWith('.') && !from.startsWith('/')) foreign.push(`${file}: ${from}`);
    }
  }
  assert.deepEqual(foreign, []);
});
