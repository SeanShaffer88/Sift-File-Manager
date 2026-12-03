// THIRD-PARTY-NOTICES.txt: the licences of everything that is not Sift's own
// and is handed out with it.
//
//   node tools/third-party-notices.mjs --manifest-path native/Cargo.toml \
//        --target x86_64-pc-windows-msvc --out payload/THIRD-PARTY-NOTICES.txt
//
// A release hands people a program, and the program is mostly other people's
// work: the window toolkit, the Rust standard library, four fonts. Nearly all of
// it is under licences whose one condition is that the licence travels with
// every copy. Publishing source never raised the question; publishing a binary
// does, so the setup program installs this file beside sift.exe.
//
// It is generated, at build time, from the build's own answer to "what is in
// this". A list kept by hand would be right on the day it was written.
//
// What it does, and where it stops:
//
//   * With --compiled, asks cargo which packages it compiled for the release
//     build, and lists exactly those. (The build has already happened; asking
//     again costs nothing and returns the same record.) Without it, walks the
//     dependency graph `cargo metadata` describes, leaving out what only tests
//     use; that graph is drawn without regard to which features are switched
//     on, so it names more than is built. Either way build-time packages stay
//     in: over-crediting is harmless and the alternative is deciding, per
//     package, what "contains" means.
//   * Takes each package's licence files as they were published. A text shared
//     by many packages is printed once, with the packages it applies to.
//   * Some packages are published without their licence text — all of egui's
//     are. Those texts are kept in native/notices/, taken from the package's
//     repository at the same version, and named in native/notices/index.json.
//   * A package with no text from either place, which can be used under
//     Apache-2.0, is credited under that licence with its one standard text.
//   * Stops the build if a package still has no text, or if its licence is not
//     one that asks only for a notice. Both are for a person to look at, and a
//     build that carried on would ship the mistake.
//   * Adds the Rust standard library, which is in every Rust program and in no
//     lockfile, with the account of its contents that the toolchain carries.
//   * Says what the setup program is. Since 1.8.0 it is not built from Sift:
//     it is CrimsonInstall, the release pinned in native/crimsoninstall.json,
//     and a copy of it stays beside sift.exe as Uninstall.exe. It is by Sift's
//     author and under the same licence, so it is not third-party software;
//     what it was built from is, and its release does not list that. The file
//     says so, and says what its source says.
//
// It does not judge whether a notice is sufficient in law. It makes sure that
// what the authors published as their licence goes wherever their code goes.
//
// Node built-ins only.
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, '..');

// A licence file, by the names people give them: LICENSE, LICENSE-MIT,
// LICENSE.APACHE, license-apache-2.0, LICENSE_MIT, COPYING, NOTICE, UNLICENSE.
const LICENCE_NAME = /^(licen[cs]es?|copying|copyright|notice|unlicense|patents)([-._ ].*)?$/i;
// ...unless it is plainly not a text to print.
const NOT_A_TEXT = /\.(html?|rs|toml|json|ya?ml|png|svg|ttf|otf|py|sh|js)$/i;

// Licences whose condition for handing out a binary is a copy of the notice.
// A package under anything else stops the build until someone has read it.
export const NOTICE_ONLY = new Set([
  '0BSD',
  'Apache-2.0',
  'Apache-2.0 WITH LLVM-exception',
  'BSD-2-Clause',
  'BSD-3-Clause',
  'BSL-1.0',
  'CC0-1.0',
  'ISC',
  'MIT',
  'MIT-0',
  'OFL-1.1',
  'Ubuntu-font-1.0',
  'Unicode-3.0',
  'Unicode-DFS-2016',
  'Unlicense',
  'Zlib',
]);

// Packages that carry licence texts somewhere other than their top folder.
// egui's default fonts are files of other people's, each with its own licence
// beside it; the two named are the ones the font licences themselves require.
const ELSEWHERE = {
  epaint_default_fonts: { dir: 'fonts', match: /\.txt$/i, required: ['OFL.txt', 'UFL.txt'] },
};

// The Rust project's own licence files, by the names it gives them.
const RUST_FILES = ['COPYRIGHT', 'LICENSE-APACHE', 'LICENSE-MIT'];
// Its account of what the standard library contains, which a toolchain carries.
const RUST_ACCOUNT = 'COPYRIGHT-library.html';

// ---------------------------------------------------------------- expressions

// Whether an SPDX licence expression can be met using only `allowed` licences.
// "A OR B" needs one side, "A AND B" both. The old "A/B" spelling means OR.
export function permitted(expression, allowed = NOTICE_ONLY) {
  const tokens = String(expression ?? '')
    .replace(/\//g, ' OR ')
    .replace(/([()])/g, ' $1 ')
    .split(/\s+/)
    .filter(Boolean);
  if (tokens.length === 0) return false;
  let at = 0;
  const peek = () => tokens[at];
  const word = (w) => peek() !== undefined && peek().toUpperCase() === w;

  function atom() {
    if (peek() === '(') {
      at += 1;
      const inner = either();
      if (peek() !== ')') throw new Error('unbalanced');
      at += 1;
      return inner;
    }
    const id = tokens[at++];
    if (id === undefined || id === ')' || /^(AND|OR|WITH)$/i.test(id)) throw new Error('expected a licence');
    let name = id.replace(/\+$/, '');
    if (word('WITH')) {
      at += 1;
      const exception = tokens[at++];
      if (exception === undefined) throw new Error('expected an exception');
      name = `${name} WITH ${exception}`;
    }
    return allowed.has(name);
  }
  function both() {
    let ok = atom();
    while (word('AND')) {
      at += 1;
      const right = atom();
      ok = ok && right;
    }
    return ok;
  }
  function either() {
    let ok = both();
    while (word('OR')) {
      at += 1;
      const right = both();
      ok = ok || right;
    }
    return ok;
  }
  try {
    const ok = either();
    return at === tokens.length ? ok : false;
  } catch {
    return false;
  }
}

// ----------------------------------------------------------------------- text

// The same text, whatever line endings and trailing blanks it arrived with, so
// that two copies of one licence are recognised as one.
export function tidy(text) {
  return String(text)
    .replace(/^\uFEFF/, '')
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) => line.replace(/[ \t]+$/, ''))
    .join('\n')
    .replace(/^\n+/, '')
    .replace(/\n+$/, '');
}

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ', copy: '\u00a9', reg: '\u00ae' };

// One pass, so that "&amp;lt;" becomes "&lt;" and not "<".
function decode(text) {
  return text.replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (whole, body) => {
    if (body[0] === '#') {
      const hex = body[1] === 'x' || body[1] === 'X';
      const code = hex ? parseInt(body.slice(2), 16) : parseInt(body.slice(1), 10);
      return Number.isFinite(code) && code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : whole;
    }
    return ENTITIES[body.toLowerCase()] ?? whole;
  });
}

// A page of HTML as plain text: headings underlined, paragraphs apart, list
// items marked, and anything preformatted — which is where a page keeps licence
// texts — exactly as it was. Enough for a page of headings, paragraphs and
// licences; not a browser.
export function htmlToText(html) {
  let s = String(html).replace(/\r\n?/g, '\n');
  s = s.replace(/<!--[\s\S]*?-->/g, '').replace(/<!doctype[^>]*>/gi, '');
  s = s.replace(/<(head|script|style)\b[\s\S]*?<\/\1\s*>/gi, '');
  // Preformatted blocks are taken out now and put back at the end untouched.
  const kept = [];
  s = s.replace(/<pre\b[^>]*>([\s\S]*?)<\/pre\s*>/gi, (_, inner) => {
    kept.push(inner);
    return `\n\n\u0000${kept.length - 1}\u0000\n\n`;
  });
  s = s.replace(/<h([1-6])\b[^>]*>([\s\S]*?)<\/h\1\s*>/gi, (_, level, inner) => {
    const title = decode(inner.replace(/<[^>]*>/g, '')).replace(/\s+/g, ' ').trim();
    const mark = level === '1' ? '=' : level === '2' ? '-' : '';
    const rule = mark ? `\n${mark.repeat(Math.max(title.length, 1))}` : '';
    // Entities are decoded once more below, with everything else.
    return `\n\n${title.replace(/&/g, '&amp;').replace(/</g, '&lt;')}${rule}\n\n`;
  });
  // The items of a list stay together: nothing between one's end and the next.
  s = s.replace(/<\/li\s*>\s*(?=<li\b)/gi, '');
  s = s.replace(/<li\b[^>]*>/gi, '\n- ').replace(/<\/li\s*>/gi, '\n');
  s = s.replace(/<br\s*\/?>/gi, '\n');
  s = s.replace(/<\/?(p|div|ul|ol|details|summary|table|tr|section|body|html)\b[^>]*>/gi, '\n\n');
  s = s.replace(/<[^>]*>/g, '');
  s = decode(s);
  s = s
    .split('\n')
    .map((line) => line.replace(/[ \t\u00a0]+/g, ' ').trim())
    .join('\n')
    .replace(/\n{3,}/g, '\n\n');
  s = s.replace(/\u0000(\d+)\u0000/g, (_, i) =>
    decode(kept[Number(i)].replace(/<[^>]*>/g, ''))
      .replace(/^\s*\n/, '')
      .replace(/\s+$/, '')
  );
  return s.trim();
}

// ---------------------------------------------------------------------- graph

// Every package reachable from the workspace's own, not counting what only
// tests need.
export function shipped(metadata) {
  const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
  const seen = new Set();
  const queue = [...metadata.workspace_members];
  while (queue.length > 0) {
    const id = queue.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    const node = nodes.get(id);
    if (!node) throw new Error(`the dependency graph names ${id} and does not describe it`);
    for (const dep of node.deps ?? []) {
      // No dep_kinds at all is an old cargo; treat the edge as a normal one.
      const kinds = dep.dep_kinds ?? [{ kind: null }];
      if (kinds.some((k) => k.kind !== 'dev')) queue.push(dep.pkg);
    }
  }
  return seen;
}

// The packages cargo compiled, from what `cargo build --message-format=json`
// prints: one JSON object a line, of which those about a compiled crate name
// the package it belongs to. A build script and the crate it is for are two
// artifacts of one package.
export function compiledPackages(output) {
  const ids = new Set();
  for (const line of String(output).split('\n')) {
    if (!line.startsWith('{')) continue;
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      continue;
    }
    if (message.reason === 'compiler-artifact' && typeof message.package_id === 'string') ids.add(message.package_id);
  }
  return ids;
}

const byName = (a, b) => a.localeCompare(b, 'en');

// The licence files in one folder, by name.
function textsIn(dir, match, io) {
  let names;
  try {
    names = io.list(dir);
  } catch {
    return [];
  }
  const found = [];
  for (const name of [...names].sort(byName)) {
    if (!match.test(name) || NOT_A_TEXT.test(name)) continue;
    const full = path.join(dir, name);
    if (io.isDir(full)) {
      // A LICENSES/ folder: one level, and everything in it is a text.
      for (const inner of [...io.list(full)].sort(byName)) {
        const innerPath = path.join(full, inner);
        if (!io.isDir(innerPath) && !NOT_A_TEXT.test(inner)) {
          found.push({ file: `${name}/${inner}`, text: tidy(io.read(innerPath)) });
        }
      }
    } else {
      found.push({ file: name, text: tidy(io.read(full)) });
    }
  }
  return found.filter((t) => t.text.length > 0);
}

const realIo = {
  list: (dir) => fs.readdirSync(dir),
  isDir: (p) => fs.statSync(p).isDirectory(),
  read: (p) => fs.readFileSync(p, 'utf8'),
};

// What is kept in this repository for packages published without a licence
// text: `byPackage` maps "name version" to { dir, from }, and `standard` is the
// licences that have one text for every project, each as { licence, text, from }.
export function readSupplements(dir, io = realIo) {
  const kept = { byPackage: new Map(), standard: [] };
  let index;
  try {
    index = JSON.parse(io.read(path.join(dir, 'index.json')));
  } catch (e) {
    if (e.code === 'ENOENT') return kept;
    throw new Error(`${path.join(dir, 'index.json')}: ${e.message}`);
  }
  for (const entry of index.texts ?? []) {
    for (const pkg of entry.packages ?? []) {
      if (kept.byPackage.has(pkg)) throw new Error(`${dir}/index.json names ${pkg} twice`);
      kept.byPackage.set(pkg, { dir: path.join(dir, entry.dir), from: entry.from });
    }
  }
  for (const entry of index.standard ?? []) {
    const text = tidy(io.read(path.join(dir, entry.file)));
    if (!text) throw new Error(`${dir}/${entry.file} is empty`);
    kept.standard.push({ licence: entry.licence, text, from: entry.from });
  }
  return kept;
}

const NOTHING_KEPT = { byPackage: new Map(), standard: [] };

// The standard library, credited from the toolchain that built the program.
function standardLibrary(rust, supplements, io, problems) {
  let texts = [];
  let supplied = null;
  for (const name of RUST_FILES) {
    try {
      const text = tidy(io.read(path.join(rust.docs, name)));
      if (text) texts.push({ file: name, text });
    } catch {
      // Not carried by this toolchain; see below.
    }
  }
  if (texts.length < RUST_FILES.length) {
    const kept = supplements.byPackage.get('rust-std');
    const keptTexts = kept ? textsIn(kept.dir, LICENCE_NAME, io) : [];
    if (keptTexts.length > 0) {
      texts = keptTexts;
      supplied = kept.from;
    } else if (texts.length === 0) {
      problems.push(`the Rust toolchain has no licence texts in ${rust.docs}, and native/notices has none under "rust-std"`);
    }
  }
  let account = false;
  try {
    const text = tidy(htmlToText(io.read(path.join(rust.docs, RUST_ACCOUNT))));
    if (text) {
      texts.push({ file: `${RUST_ACCOUNT}, as plain text`, text });
      account = true;
    }
  } catch {
    // An older toolchain, or one installed without it. Said in the file.
  }
  return {
    name: 'The Rust standard library',
    version: rust.version,
    license: 'MIT OR Apache-2.0',
    repository: 'https://github.com/rust-lang/rust',
    texts,
    supplied,
    standard: null,
    account,
  };
}

// Everything the notices file says, as data. `problems` is what a person has to
// settle before this may be shipped; the caller decides what to do about them.
//
// `only`, if given, is the set of packages cargo compiled: the list is then
// exactly those. Otherwise it is everything the dependency graph can reach.
export function collect({ metadata, supplements = NOTHING_KEPT, rust = null, only = null, io = realIo }) {
  const ids = only ?? shipped(metadata);
  const problems = [];
  const packages = [];
  if (only) {
    // The two answers come from the same cargo and name packages the same way.
    // If they ever stop agreeing, the list would quietly come up short.
    const described = new Set(metadata.packages.map((pkg) => pkg.id));
    const unknown = [...only].filter((id) => !described.has(id));
    if (unknown.length > 0) {
      problems.push(`cargo compiled ${unknown.length} package(s) that its own description of the build does not name, the first being ${unknown[0]}`);
    }
  }
  const root = path.resolve(metadata.workspace_root);
  for (const pkg of metadata.packages) {
    if (!ids.has(pkg.id)) continue;
    const dir = path.dirname(pkg.manifest_path);
    // Ours: it came from no registry, and it lives under this workspace. A
    // package found by path anywhere else is somebody else's, however it got
    // there.
    const fromRoot = path.relative(root, path.resolve(dir));
    const inside = !fromRoot.startsWith('..') && !path.isAbsolute(fromRoot);
    if ((pkg.source === null || pkg.source === undefined) && inside) continue;

    const label = `${pkg.name} ${pkg.version}`;
    let texts = textsIn(dir, LICENCE_NAME, io);
    if (pkg.license_file && !texts.some((t) => t.file === pkg.license_file)) {
      try {
        const text = tidy(io.read(path.join(dir, pkg.license_file)));
        if (text) texts.push({ file: pkg.license_file, text });
      } catch {
        // Named and not shipped: the same as not named.
      }
    }
    // Texts for other people's files that the package carries. They do not
    // cover the package's own code, so they do not count as its licence text.
    let carried = [];
    const elsewhere = ELSEWHERE[pkg.name];
    if (elsewhere) {
      carried = textsIn(path.join(dir, elsewhere.dir), elsewhere.match, io).map((t) => ({
        file: `${elsewhere.dir}/${t.file}`,
        text: t.text,
      }));
      for (const name of elsewhere.required) {
        if (!carried.some((t) => t.file === `${elsewhere.dir}/${name}`)) {
          problems.push(`${label}: ${elsewhere.dir}/${name} is not in the package; it is the licence of something the package carries`);
        }
      }
    }

    let supplied = null;
    let standard = null;
    if (texts.length === 0) {
      const kept = supplements.byPackage.get(label);
      const fallback = supplements.standard.find((s) => permitted(pkg.license, new Set([s.licence])));
      if (kept) {
        texts = textsIn(kept.dir, LICENCE_NAME, io);
        supplied = kept.from;
        if (texts.length === 0) {
          problems.push(`${label}: ${kept.dir} is named for it in the index and holds no licence text`);
        }
      } else if (fallback) {
        texts = [{ file: `${fallback.licence}, the standard text`, text: fallback.text }];
        standard = fallback.licence;
      } else {
        problems.push(
          `${label}: published without a licence text (${pkg.license ?? 'no licence named'}; ${pkg.repository ?? 'no repository named'}). ` +
            'Put its texts in native/notices/ and name the package in index.json.'
        );
      }
    }
    // A licence file with no expression still says what the terms are; with
    // neither, the problem is the one reported above.
    if (pkg.license && !permitted(pkg.license)) {
      problems.push(`${label}: its licence, ${pkg.license}, is not one that asks only for a notice. Someone has to read it.`);
    }
    packages.push({
      name: pkg.name,
      version: pkg.version,
      license: pkg.license ?? null,
      repository: pkg.repository ?? null,
      texts: texts.concat(carried),
      supplied,
      standard,
    });
  }
  packages.sort((a, b) => byName(a.name, b.name) || byName(a.version, b.version));
  if (packages.length === 0) {
    problems.push('the dependency graph has no third-party package in it, which cannot be right for a program with a window');
  }
  const std = rust ? standardLibrary(rust, supplements, io, problems) : null;
  return { packages, std, problems, exact: only !== null };
}

// --------------------------------------------------------------------- render

const RULE = '='.repeat(78);
const THIN = '-'.repeat(78);

// The file. `eol` is the line ending it is written with.
// A paragraph as lines no wider than the rules above and below it. A word
// longer than a line gets a line to itself; nothing is ever cut.
export function wrap(paragraph, width = RULE.length) {
  const lines = [];
  let line = '';
  for (const word of paragraph.split(/\s+/).filter(Boolean)) {
    if (line && line.length + 1 + word.length > width) {
      lines.push(line);
      line = word;
    } else {
      line = line ? `${line} ${word}` : word;
    }
  }
  if (line) lines.push(line);
  return lines;
}

export function render({ packages, std, exact = false }, { version, target, eol = '\r\n', setup = null }) {
  const entries = std ? [std, ...packages] : [...packages];
  // Each distinct text once, in the order it is first needed.
  const texts = [];
  const numberOf = new Map();
  const numbers = new Map();
  for (const entry of entries) {
    const own = [];
    for (const t of entry.texts) {
      let n = numberOf.get(t.text);
      if (n === undefined) {
        n = texts.length + 1;
        numberOf.set(t.text, n);
        texts.push({ n, text: t.text, uses: [] });
      }
      texts[n - 1].uses.push(`${entry.name} ${entry.version} (${t.file})`);
      if (!own.includes(n)) own.push(n);
    }
    numbers.set(entry, own);
  }

  const out = [];
  out.push(`Third-party software in Sift ${version}`);
  out.push(RULE);
  out.push('');
  out.push('Sift is the work of Sean Shaffer and is under the MIT License: see LICENSE.txt');
  out.push('in this folder. The programs here also contain, or were built with, software');
  out.push('written by other people, which stays under its own licences. This file lists');
  out.push('that software and reproduces each licence as its authors published it.');
  out.push('');
  const built = target ? ` for ${target}` : '';
  const from = exact
    ? `from the build's own record of the packages it compiled${built}`
    : `from the list of packages the build can draw on${built}, which may name more than it used`;
  out.push(
    ...wrap(
      `It was written when this copy was built, ${from}: ${packages.length} packages${std ? ', and the Rust standard library' : ''}. ` +
        'Some of them only take part in building the program and leave nothing in it; they are listed all the same. ' +
        'The fonts in the window come with the package epaint_default_fonts; their licences are the texts listed under it.'
    )
  );
  out.push('');
  if (setup) {
    // The one place this file speaks of a program that is not sift.exe.
    const listed = packages.some((p) => p.name === 'windows-sys') && std;
    out.push(
      ...wrap(
        'The setup program that installs Sift, and the Uninstall.exe it leaves in this folder, are not built from Sift. ' +
          `They are ${setup.name} ${setup.version} (${setup.source}), also the work of Sean Shaffer and under the MIT License. ` +
          'Its release does not carry a list of what it was built from. Its source says: windows-sys and the Rust standard library, ' +
          (listed
            ? 'both of which are listed below because sift.exe is built from them too; '
            : 'each of which may be used under the MIT License or the Apache License 2.0; ') +
          'and the GNU tools for Windows, whose runtime (MinGW-w64) is part of every program they build. ' +
          'The notice of that runtime is not reproduced in this file.'
      )
    );
    out.push('');
  }
  out.push('A licence shared by several packages is printed once. The numbers after each');
  out.push('package say which of the texts below are its own.');
  out.push('');
  out.push('');
  out.push('PACKAGES');
  out.push(THIN);
  for (const entry of entries) {
    const own = numbers.get(entry);
    out.push('');
    out.push(`${entry.name} ${entry.version}`);
    out.push(`    licence:  ${entry.license ?? 'see its text'}`);
    if (entry.repository) out.push(`    source:   ${entry.repository}`);
    out.push(`    texts:    ${own.length > 0 ? own.join(', ') : 'none'}`);
    if (entry.supplied) {
      out.push(
        entry === std
          ? '    The toolchain carries its licence as a web page. The plain text here was taken'
          : '    The package is published without its licence text. The text here was taken'
      );
      out.push(`    from ${entry.supplied}`);
    }
    if (entry.standard) {
      out.push(`    The package is published without a licence text. It may be used under`);
      out.push(`    ${entry.standard}, which has one text, the same for every project.`);
    }
    if (entry === std) {
      if (std.account) {
        out.push('    The last of its texts is the Rust project\'s own account of what the standard');
        out.push('    library contains, as carried by the toolchain that built this program.');
      } else {
        out.push('    The toolchain that built this program did not carry the Rust project\'s');
        out.push(`    account of what else the standard library contains (${RUST_ACCOUNT}).`);
      }
    }
  }
  out.push('');
  out.push('');
  out.push('LICENCE TEXTS');
  out.push(THIN);
  for (const t of texts) {
    out.push('');
    out.push(RULE);
    out.push(`Text ${t.n} of ${texts.length}, for:`);
    for (const use of t.uses) out.push(`    ${use}`);
    out.push(RULE);
    out.push('');
    out.push(...t.text.split('\n'));
    out.push('');
  }
  return out.join(eol) + eol;
}

// What to print about a run: the counts, and anything to be settled.
export function report({ packages, std, problems, exact = false }, bytes) {
  const lines = [];
  const kinds = new Map();
  for (const p of packages) {
    const licence = p.license ?? '(none named)';
    kinds.set(licence, (kinds.get(licence) ?? 0) + 1);
  }
  const distinct = new Set(packages.concat(std ? [std] : []).flatMap((p) => p.texts.map((t) => t.text))).size;
  lines.push(`third-party notices: ${packages.length} packages, ${distinct} distinct licence texts, ${bytes} bytes`);
  lines.push(exact ? '  listed: the packages cargo compiled for the release build' : '  listed: every package the dependency graph can reach, compiled or not');
  for (const [licence, n] of [...kinds].sort((a, b) => b[1] - a[1] || byName(a[0], b[0]))) {
    lines.push(`  ${String(n).padStart(4)}  ${licence}`);
  }
  if (std) {
    const from = std.supplied ? 'texts from native/notices' : std.texts.length > 0 ? "the toolchain's own texts" : 'no texts';
    const account = std.account ? `and its ${RUST_ACCOUNT}` : `the toolchain has no ${RUST_ACCOUNT}`;
    lines.push(`  the Rust standard library (${std.version}): ${from}; ${account}`);
  }
  const supplied = packages.filter((p) => p.supplied).map((p) => `${p.name} ${p.version}`);
  if (supplied.length > 0) lines.push(`  texts from native/notices for: ${supplied.join(', ')}`);
  const standard = packages.filter((p) => p.standard).map((p) => `${p.name} ${p.version}`);
  if (standard.length > 0) lines.push(`  published with no licence text, credited under a standard one: ${standard.join(', ')}`);
  for (const problem of problems) lines.push(`PROBLEM: ${problem}`);
  return lines.join('\n');
}

// ----------------------------------------------------------------------- main

function options(argv) {
  const names = {
    '--manifest-path': 'manifest',
    '--target': 'target',
    '--out': 'out',
    '--version': 'version',
    '--metadata': 'metadata',
    '--supplements': 'supplements',
    '--sysroot': 'sysroot',
  };
  const opts = { supplements: path.join(REPO, 'native', 'notices'), compiled: false };
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--compiled') {
      opts.compiled = true;
      continue;
    }
    const key = names[argv[i]];
    if (!key) throw new Error(`unknown option ${argv[i]}`);
    if (i + 1 >= argv.length) throw new Error(`${argv[i]} needs a value`);
    opts[key] = argv[++i];
  }
  if (!opts.manifest && !opts.metadata) throw new Error('--manifest-path is required');
  if (opts.compiled && !opts.manifest) throw new Error('--compiled asks cargo, and needs --manifest-path');
  if (!opts.out) throw new Error('--out is required');
  return opts;
}

function run(file, args, cwd) {
  return execFileSync(file, args, { cwd, encoding: 'utf8', maxBuffer: 512 * 1024 * 1024, stdio: ['ignore', 'pipe', 'inherit'] });
}

// What the setup program is, from the file that pins it. Nothing, if this
// checkout has none: then the setup program is built from Sift's own crates,
// which the list covers already.
export function setupProgram(repo = REPO) {
  const file = path.join(repo, 'native', 'crimsoninstall.json');
  if (!fs.existsSync(file)) return null;
  const pin = JSON.parse(fs.readFileSync(file, 'utf8')).crimsoninstall;
  return { name: 'CrimsonInstall', version: pin.version, source: 'https://github.com/SeanShaffer88/CrimsonInstall' };
}

function main(argv) {
  const opts = options(argv);
  // cargo is run from the workspace's own folder, so that it reads the same
  // configuration there as the build did. Run from anywhere else it would
  // consider the program out of date and build it again, differently.
  const workspace = opts.manifest ? path.dirname(path.resolve(opts.manifest)) : undefined;
  let metadata;
  if (opts.metadata) {
    metadata = JSON.parse(fs.readFileSync(opts.metadata, 'utf8'));
  } else {
    const args = ['metadata', '--format-version', '1', '--locked'];
    if (opts.target) args.push('--filter-platform', opts.target);
    metadata = JSON.parse(run('cargo', args, workspace));
  }
  let only = null;
  if (opts.compiled) {
    only = compiledPackages(run('cargo', ['build', '--release', '--locked', '--message-format=json'], workspace));
    if (only.size === 0) throw new Error('cargo reported no compiled package for the release build');
  }
  // Which toolchain built it, and where its own licence texts are.
  let rust = null;
  try {
    // Asked from the workspace too: which toolchain answers can depend on the
    // folder it is asked from.
    const sysroot = opts.sysroot ?? run('rustc', ['--print', 'sysroot'], workspace).trim();
    const version = opts.sysroot ? 'as installed' : run('rustc', ['--version'], workspace).trim().replace(/^rustc /, '');
    rust = { version, docs: path.join(sysroot, 'share', 'doc', 'rust') };
  } catch (e) {
    console.error(`third-party-notices: could not ask rustc where it is installed: ${e.message}`);
  }
  const version = opts.version ?? JSON.parse(fs.readFileSync(path.join(REPO, 'package.json'), 'utf8')).version;
  const model = collect({ metadata, supplements: readSupplements(opts.supplements), rust, only });
  if (!rust) model.problems.push('the Rust toolchain could not be asked for its licence texts');
  const text = render(model, { version, target: opts.target, setup: setupProgram() });
  fs.mkdirSync(path.dirname(path.resolve(opts.out)), { recursive: true });
  // Written even when something is unsettled, so that what was found can be
  // read; the exit code is what says whether it may be shipped.
  fs.writeFileSync(opts.out, text);
  console.log(report(model, Buffer.byteLength(text)));
  if (model.problems.length > 0) {
    console.error(`third-party-notices: ${model.problems.length} thing(s) to settle before this can be shipped`);
    process.exitCode = 1;
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(`third-party-notices: ${e.message}`);
    process.exitCode = 1;
  }
}
