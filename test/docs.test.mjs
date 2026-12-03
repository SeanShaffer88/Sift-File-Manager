// The documents, where a machine can check them.
//
// A table of contents is a list of promises about headings, and a README that
// has been taken apart and put back together breaks them quietly: the link is
// still blue, and goes nowhere. So every link from one of these files to a
// heading or to another file is followed.
//
// And the one place the README and the product disagreed, until 1.7.0, is
// held: what the screen calls the second retriever is what the documents call
// it.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { DENSE_LABEL, hitBadge, retrieverLabel, DENSE_TITLE } from '../public/js/labels.js';

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const DOCS = [
  'README.md',
  'ROADMAP.md',
  'CONTRIBUTING.md',
  'docs/OPERATING.md',
  'docs/FINDINGS.md',
  'docs/BENCHMARKS.md',
  'docs/SEARCH.md',
  'docs/ARCHITECTURE.md',
  'docs/NATIVE.md',
  'docs/shots/README.md',
  'native/README.md',
  'assets/README.md',
];

const read = (rel) => fs.readFileSync(path.join(REPO, rel), 'utf8');

/** Markdown with its code taken out: a link inside a code block is not a link. */
function prose(markdown) {
  return markdown.replace(/```[\s\S]*?```/g, '').replace(/`[^`\n]*`/g, '');
}

/** The anchor GitHub gives a heading. */
function slug(heading) {
  return heading
    .trim()
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1') // a link in a heading is its text
    .replace(/[`*_]/g, '')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s-]/gu, '')
    .replace(/\s/g, '-');
}

function anchorsOf(markdown) {
  const seen = new Map();
  const out = new Set();
  const noFences = markdown.replace(/```[\s\S]*?```/g, '');
  for (const m of noFences.matchAll(/^#{1,6}\s+(.+?)\s*$/gm)) {
    const base = slug(m[1]);
    const n = seen.get(base) || 0;
    seen.set(base, n + 1);
    out.add(n === 0 ? base : `${base}-${n}`);
  }
  return out;
}

test('every link from a document to a heading or a file goes somewhere', () => {
  const broken = [];
  const anchors = new Map();
  const anchorsIn = (rel) => {
    if (!anchors.has(rel)) anchors.set(rel, anchorsOf(read(rel)));
    return anchors.get(rel);
  };
  for (const doc of DOCS) {
    const text = prose(read(doc));
    for (const m of text.matchAll(/\]\(([^)\s]+)\)/g)) {
      const target = m[1];
      if (/^[a-z]+:/i.test(target)) continue; // https:, mailto:
      const [file, hash] = target.split('#');
      const rel = file ? path.normalize(path.join(path.dirname(doc), file)) : doc;
      if (!fs.existsSync(path.join(REPO, rel))) {
        broken.push(`${doc}: ${target} — there is no ${rel}`);
        continue;
      }
      if (hash && rel.endsWith('.md') && !anchorsIn(rel).has(hash)) {
        broken.push(`${doc}: ${target} — ${rel} has no heading that makes #${hash}`);
      }
    }
  }
  assert.deepEqual(broken, []);
});

test('the README has a way in for each kind of reader, and its contents list its sections', () => {
  const readme = read('README.md');
  const top = readme.slice(0, readme.indexOf('## Contents'));
  for (const needle of ['**use it**', '**change it**', '**judge it**', '[LICENSE](LICENSE)', 'git clone', 'npm start', 'SmartScreen', '**a preview**']) {
    assert.ok(top.includes(needle), `the top of the README has lost ${needle}`);
  }
  const contents = readme.slice(readme.indexOf('## Contents'), readme.indexOf('## Why this is not another mockup'));
  const sections = [...readme.replace(/```[\s\S]*?```/g, '').matchAll(/^## (.+)$/gm)].map((m) => m[1]).filter((h) => h !== 'Contents');
  for (const h of sections) {
    assert.ok(contents.includes(`(#${slug(h)})`), `the contents do not list "${h}"`);
  }
});

test('the screen and the documents use the same word for the second retriever', () => {
  assert.equal(DENSE_LABEL, 'fuzzy');
  assert.equal(retrieverLabel('semantic'), 'fuzzy');
  assert.equal(retrieverLabel('keyword'), 'keyword');
  assert.match(DENSE_TITLE, /does not know synonyms/);

  assert.deepEqual(
    [
      hitBadge({ matched_by: ['keyword'] }).text,
      hitBadge({ matched_by: ['semantic'] }).text,
      hitBadge({ matched_by: ['keyword', 'semantic'] }).text,
      hitBadge({ matched_by: ['semantic'], semantic_confidence: 'weak' }).text,
      // Found by its words as well: not weak, whatever the cosine says.
      hitBadge({ matched_by: ['keyword', 'semantic'], semantic_confidence: 'weak' }).text,
    ],
    ['keyword', 'fuzzy', 'keyword + fuzzy', 'fuzzy · weak match', 'keyword + fuzzy']
  );
  for (const hit of [{ matched_by: ['keyword'] }, { matched_by: ['semantic'] }, { matched_by: ['keyword', 'semantic'] }]) {
    assert.ok(hitBadge(hit).title.length > 20, 'every badge says what it means to whoever points at it');
  }

  // Nothing a person reads on the page still promises meaning.
  for (const file of ['public/js/app.js', 'public/js/shell.js', 'public/index.html']) {
    const src = read(file);
    for (const gone of ['>Semantic<', 'keyword + semantic', 'semantic · weak', 'Search by meaning', 'semantic search', 'the semantic index']) {
      assert.ok(!src.includes(gone), `${file} still says "${gone}"`);
    }
  }
  // And the documents describe the badge by the word it has.
  const readme = read('README.md');
  assert.ok(readme.includes('`keyword`, `fuzzy`'), 'the README names the badges');
  assert.ok(!/###[^\n]*Semantic search/.test(readme), 'a heading still calls it semantic search');
  assert.ok(read('docs/SEARCH.md').includes('`fuzzy · weak match`'));
});
