// A method defined twice in one class: the second silently replaces the
// first. confirmSheet was, and the delete, copy and move confirmations lost
// their list of items and their warning about conflicts. Nothing in the
// page is run by a test, so this reads the source.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const DIR = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'public', 'js');

test('no class in the page defines a method twice', () => {
  const twice = [];
  for (const file of fs.readdirSync(DIR).filter((f) => f.endsWith('.js'))) {
    let cls = null;
    let seen = new Map();
    fs.readFileSync(path.join(DIR, file), 'utf8')
      .split(/\r?\n/)
      .forEach((line, i) => {
        const c = /^(?:export\s+)?(?:default\s+)?class\s+(\w+)/.exec(line);
        if (c) {
          cls = c[1];
          seen = new Map();
          return;
        }
        if (line.startsWith('}')) cls = null;
        if (!cls) return;
        // A method begins two spaces in: name( or async/static/get/set name(.
        const m = /^ {2}((?:static\s+)?(?:async\s+)?(?:get\s+|set\s+)?)([A-Za-z_$][\w$]*)\s*\(/.exec(line);
        if (!m || ['if', 'for', 'while', 'switch', 'catch', 'return'].includes(m[2])) return;
        const key = `${/get\s/.test(m[1]) ? 'get ' : /set\s/.test(m[1]) ? 'set ' : ''}${/static/.test(m[1]) ? 'static ' : ''}${m[2]}`;
        if (seen.has(key)) twice.push(`${file}: ${cls}.${key} at lines ${seen.get(key)} and ${i + 1}`);
        else seen.set(key, i + 1);
      });
  }
  assert.deepEqual(twice, []);
});
