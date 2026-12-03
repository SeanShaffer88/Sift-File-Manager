// THIRD-PARTY-NOTICES.txt is installed beside sift.exe, and what it has to get
// right is legal rather than visible: every licence the build's dependencies
// were published under goes out with the program. Nothing shows a missing one,
// so these tests hold the rules the generator works by, on a small graph made
// up for the purpose. The real graph is only ever resolved in CI, which prints
// what it found.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { collect, compiledPackages, htmlToText, permitted, readSupplements, render, report, setupProgram, shipped, tidy, wrap } from '../tools/third-party-notices.mjs';

const MIT = (who) => `Copyright (c) ${who}\n\nPermission is hereby granted, free of charge...`;
const APACHE = '                                 Apache License\n                           Version 2.0, January 2004';

// A file system that is a map from path to text.
function disk(files) {
  const norm = (p) => p.split(path.sep).join('/');
  const all = Object.keys(files);
  return {
    list(dir) {
      const prefix = `${norm(dir)}/`;
      const names = new Set(all.filter((f) => f.startsWith(prefix)).map((f) => f.slice(prefix.length).split('/')[0]));
      if (names.size === 0) throw Object.assign(new Error('no such folder'), { code: 'ENOENT' });
      return [...names];
    },
    isDir: (p) => all.some((f) => f.startsWith(`${norm(p)}/`)),
    read(p) {
      const text = files[norm(p)];
      if (text === undefined) throw Object.assign(new Error(`no such file ${p}`), { code: 'ENOENT' });
      return text;
    },
  };
}

function pkg(name, version, more = {}) {
  const ours = more.ours === true;
  return {
    name,
    version,
    id: `${name}@${version}`,
    license: 'license' in more ? more.license : 'MIT OR Apache-2.0',
    license_file: more.license_file ?? null,
    repository: more.repository ?? `https://example.org/${name}`,
    authors: [],
    source: ours ? null : 'registry+https://github.com/rust-lang/crates.io-index',
    manifest_path: ours ? `/ws/${name}/Cargo.toml` : `/reg/${name}-${version}/Cargo.toml`,
  };
}

const edge = (id, ...kinds) => ({ name: id.split('@')[0], pkg: id, dep_kinds: kinds.map((kind) => ({ kind, target: null })) });

// app -> toolkit -> shared;  app -(build)-> gen;  app -(dev)-> harness -> only_tests
function graph() {
  return {
    workspace_root: '/ws',
    workspace_members: ['app@1.0.0'],
    packages: [
      pkg('app', '1.0.0', { ours: true }),
      pkg('core', '1.0.0', { ours: true }),
      pkg('toolkit', '0.3.0'),
      pkg('shared', '2.0.0'),
      pkg('gen', '0.1.0', { license: 'Zlib' }),
      pkg('harness', '9.0.0'),
      pkg('only_tests', '9.0.0'),
    ],
    resolve: {
      nodes: [
        { id: 'app@1.0.0', deps: [edge('core@1.0.0', null), edge('toolkit@0.3.0', null), edge('gen@0.1.0', 'build'), edge('harness@9.0.0', 'dev')] },
        { id: 'core@1.0.0', deps: [edge('shared@2.0.0', null)] },
        { id: 'toolkit@0.3.0', deps: [edge('shared@2.0.0', null)] },
        // A cycle through a dev edge, as real graphs have.
        { id: 'shared@2.0.0', deps: [edge('toolkit@0.3.0', 'dev')] },
        { id: 'gen@0.1.0', deps: [] },
        { id: 'harness@9.0.0', deps: [edge('only_tests@9.0.0', null)] },
        { id: 'only_tests@9.0.0', deps: [] },
      ],
    },
  };
}

const FILES = {
  '/reg/toolkit-0.3.0/LICENSE-MIT': MIT('2020 Toolkit Authors'),
  '/reg/toolkit-0.3.0/LICENSE-APACHE': APACHE,
  '/reg/toolkit-0.3.0/README.md': 'not a licence',
  '/reg/shared-2.0.0/license-mit': MIT('2019 Shared Authors'),
  '/reg/shared-2.0.0/license-apache-2.0': `${APACHE}\r\n\r\n`,
  '/reg/gen-0.1.0/LICENSE.md': 'zlib terms',
  '/reg/harness-9.0.0/LICENSE': 'harness terms',
  '/reg/only_tests-9.0.0/LICENSE': 'test-only terms',
};

// FILES without the licence files of one package.
function without(name) {
  return Object.fromEntries(Object.entries(FILES).filter(([file]) => !file.startsWith(`/reg/${name}-`) || file.endsWith('README.md')));
}

// What is kept in a repository, as readSupplements would return it.
function kept(files, index) {
  return readSupplements('/kept', disk({ ...files, '/kept/index.json': JSON.stringify(index) }));
}

test('a licence expression is met only by licences that ask for a notice and no more', () => {
  for (const ok of [
    'MIT',
    'MIT OR Apache-2.0',
    'Apache-2.0 OR MIT',
    'MIT/Apache-2.0',
    'MIT or Apache-2.0',
    'Zlib OR Apache-2.0 OR MIT',
    '(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0',
    'Apache-2.0 WITH LLVM-exception',
    'Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT',
    'GPL-3.0 OR MIT',
    '(GPL-3.0 AND MIT) OR ISC',
    'Unicode-3.0',
    'BSD-3-Clause AND MIT',
  ]) {
    assert.equal(permitted(ok), true, ok);
  }
  for (const bad of [
    'GPL-3.0',
    'LGPL-2.1-or-later',
    'MPL-2.0',
    'MIT AND GPL-3.0',
    'GPL-3.0 AND (MIT OR Apache-2.0)',
    // An exception this list has never heard of is not waved through on the
    // strength of the licence it is attached to.
    'Apache-2.0 WITH Some-exception',
    'GPL-2.0 WITH Classpath-exception-2.0',
    '',
    null,
    undefined,
    'MIT OR',
    '(MIT',
    'MIT)',
    'MIT Apache-2.0',
    'AND',
  ]) {
    assert.equal(permitted(bad), false, String(bad));
  }
});

test('whether one licence alone is enough is the same question with a shorter list', () => {
  const apache = new Set(['Apache-2.0']);
  assert.equal(permitted('MIT OR Apache-2.0', apache), true);
  assert.equal(permitted('Apache-2.0', apache), true);
  assert.equal(permitted('MIT/Apache-2.0', apache), true);
  assert.equal(permitted('MIT', apache), false);
  assert.equal(permitted('(MIT OR Apache-2.0) AND OFL-1.1', apache), false, 'the fonts are not under it');
  assert.equal(permitted('Apache-2.0 WITH LLVM-exception', apache), false, 'not the same licence');
});

test('one licence text is one text, whatever line endings it was saved with', () => {
  assert.equal(tidy('\uFEFFa  \r\nb\t\r\n\r\n\r\n'), 'a\nb');
  assert.equal(tidy('\n\na\n\n  b\n'), 'a\n\n  b', 'blank lines inside, and indentation, are the text');
  assert.equal(tidy(`${APACHE}\r\n\r\n`), tidy(APACHE));
});

test('what only the tests use is not in the program, and is not credited', () => {
  const ids = shipped(graph());
  assert.deepEqual([...ids].sort(), ['app@1.0.0', 'core@1.0.0', 'gen@0.1.0', 'shared@2.0.0', 'toolkit@0.3.0']);
});

test('a graph that names a package and does not describe it is refused', () => {
  const g = graph();
  g.resolve.nodes = g.resolve.nodes.filter((n) => n.id !== 'shared@2.0.0');
  assert.throws(() => shipped(g), /shared@2\.0\.0/);
});

test("every package's own licence files are found, under the names people give them", () => {
  const model = collect({ metadata: graph(), io: disk(FILES) });
  assert.deepEqual(model.problems, []);
  // Ours are not third-party, wherever they sit in the graph.
  assert.deepEqual(model.packages.map((p) => `${p.name} ${p.version}`), ['gen 0.1.0', 'shared 2.0.0', 'toolkit 0.3.0']);
  const files = Object.fromEntries(model.packages.map((p) => [p.name, p.texts.map((t) => t.file)]));
  assert.deepEqual(files, {
    gen: ['LICENSE.md'],
    shared: ['license-apache-2.0', 'license-mit'],
    toolkit: ['LICENSE-APACHE', 'LICENSE-MIT'],
  });
  // Other spellings in use: an underscore, a folder of texts, a named file.
  const g = graph();
  g.packages.find((p) => p.name === 'gen').license_file = 'docs-licence.txt';
  const odd = {
    ...without('gen'),
    '/reg/gen-0.1.0/docs-licence.txt': 'named in the manifest',
    '/reg/gen-0.1.0/LICENSE_ZLIB': 'zlib terms',
    '/reg/gen-0.1.0/LICENSES/MIT.txt': 'mit terms',
    '/reg/gen-0.1.0/LICENSE.html': '<p>not a text to print</p>',
    '/reg/gen-0.1.0/licensing.rs': 'not a licence',
  };
  const found = collect({ metadata: g, io: disk(odd) }).packages.find((p) => p.name === 'gen');
  assert.deepEqual(found.texts.map((t) => t.file), ['LICENSE_ZLIB', 'LICENSES/MIT.txt', 'docs-licence.txt']);
});

test("a package found by path outside the workspace is somebody else's", () => {
  const g = graph();
  const vendored = g.packages.find((p) => p.name === 'toolkit');
  vendored.source = null;
  vendored.manifest_path = '/elsewhere/toolkit/Cargo.toml';
  const files = { ...FILES, '/elsewhere/toolkit/LICENSE': 'toolkit terms' };
  const model = collect({ metadata: g, io: disk(files) });
  assert.ok(model.packages.some((p) => p.name === 'toolkit'), 'still credited');
});

test('a package published without a licence text stops the build, and says what to do', () => {
  const model = collect({ metadata: graph(), io: disk(without('toolkit')) });
  assert.equal(model.problems.length, 1);
  assert.match(model.problems[0], /^toolkit 0\.3\.0: published without a licence text \(MIT OR Apache-2\.0; https:\/\/example\.org\/toolkit\)/);
  assert.match(model.problems[0], /native\/notices/);
  // Still listed: the file is written either way, so it can be read.
  assert.ok(model.packages.some((p) => p.name === 'toolkit' && p.texts.length === 0));
});

test('texts kept in the repository stand in for a package that has none, by name and version', () => {
  const files = { ...without('toolkit'), '/kept/toolkit-0.3.0/LICENSE-MIT': MIT('2020 Toolkit Authors') };
  const supplements = kept(files, { texts: [{ dir: 'toolkit-0.3.0', from: 'https://example.org/toolkit/tree/v0.3.0', packages: ['toolkit 0.3.0'] }] });
  const model = collect({ metadata: graph(), supplements, io: disk(files) });
  assert.deepEqual(model.problems, []);
  const toolkit = model.packages.find((p) => p.name === 'toolkit');
  assert.deepEqual(toolkit.texts.map((t) => t.file), ['LICENSE-MIT']);
  assert.equal(toolkit.supplied, 'https://example.org/toolkit/tree/v0.3.0');

  // The next version is a different package as far as this is concerned.
  const g = graph();
  for (const p of g.packages) if (p.name === 'toolkit') Object.assign(p, pkg('toolkit', '0.4.0'), { id: p.id });
  const later = collect({ metadata: g, supplements, io: disk(files) });
  assert.equal(later.problems.length, 1);
  assert.match(later.problems[0], /^toolkit 0\.4\.0: published without a licence text/);
});

test('a package with texts of its own does not get the kept ones as well', () => {
  const files = { ...FILES, '/kept/t/LICENSE': 'stale', '/kept/standard.txt': 'the one text' };
  const supplements = kept(files, {
    texts: [{ dir: 't', from: 'x', packages: ['toolkit 0.3.0'] }],
    standard: [{ licence: 'Apache-2.0', file: 'standard.txt', from: 'y' }],
  });
  const toolkit = collect({ metadata: graph(), supplements, io: disk(files) }).packages.find((p) => p.name === 'toolkit');
  assert.equal(toolkit.supplied, null);
  assert.equal(toolkit.standard, null);
  assert.deepEqual(toolkit.texts.map((t) => t.file), ['LICENSE-APACHE', 'LICENSE-MIT']);
});

test('with no text anywhere, a package that offers Apache-2.0 is credited under its one standard text', () => {
  const files = { ...without('toolkit'), '/kept/standard.txt': `${APACHE}\n` };
  const supplements = kept(files, { standard: [{ licence: 'Apache-2.0', file: 'standard.txt', from: 'https://example.org/apache' }] });
  const model = collect({ metadata: graph(), supplements, io: disk(files) });
  assert.deepEqual(model.problems, []);
  const toolkit = model.packages.find((p) => p.name === 'toolkit');
  assert.equal(toolkit.standard, 'Apache-2.0');
  assert.equal(toolkit.supplied, null);
  assert.deepEqual(toolkit.texts, [{ file: 'Apache-2.0, the standard text', text: tidy(APACHE) }]);
  // The file says so, and the text is the one the other packages share.
  const plain = render(model, { version: '1.0.0' }).replace(/\r\n/g, '\n');
  assert.match(plain, /\ntoolkit 0\.3\.0\n.*\n.*\n {4}texts: {4}\d+\n {4}The package is published without a licence text\. It may be used under\n {4}Apache-2\.0, which has one text, the same for every project\.\n/);
  assert.equal(plain.split('Apache License\n').length - 1, 1, 'not printed a second time');
  assert.match(report(model, 1), /published with no licence text, credited under a standard one: toolkit 0\.3\.0/);

  // A licence with the authors' own copyright line in it has no standard text.
  const g = graph();
  g.packages.find((p) => p.name === 'toolkit').license = 'MIT';
  const mitOnly = collect({ metadata: g, supplements, io: disk(files) });
  assert.equal(mitOnly.problems.length, 1);
  assert.match(mitOnly.problems[0], /^toolkit 0\.3\.0: published without a licence text \(MIT;/);

  // And the texts kept for a package by name come before the standard one.
  const both = { ...files, '/kept/t/LICENSE-MIT': MIT('2020 Toolkit Authors') };
  const named = kept(both, {
    texts: [{ dir: 't', from: 'https://example.org/toolkit', packages: ['toolkit 0.3.0'] }],
    standard: [{ licence: 'Apache-2.0', file: 'standard.txt', from: 'y' }],
  });
  const exact = collect({ metadata: graph(), supplements: named, io: disk(both) }).packages.find((p) => p.name === 'toolkit');
  assert.equal(exact.standard, null);
  assert.equal(exact.supplied, 'https://example.org/toolkit');
});

test('a licence that asks for more than a notice stops the build', () => {
  const g = graph();
  g.packages.find((p) => p.name === 'gen').license = 'LGPL-3.0-only';
  const model = collect({ metadata: g, io: disk(FILES) });
  assert.equal(model.problems.length, 1);
  assert.match(model.problems[0], /^gen 0\.1\.0: its licence, LGPL-3\.0-only, is not one that asks only for a notice/);
});

test("the fonts' licences are taken from beside the fonts, and the two that demand it must be there", () => {
  const g = graph();
  g.packages.push(pkg('epaint_default_fonts', '0.31.1', { license: '(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0' }));
  g.resolve.nodes.push({ id: 'epaint_default_fonts@0.31.1', deps: [] });
  g.resolve.nodes[0].deps.push(edge('epaint_default_fonts@0.31.1', null));
  const dir = '/reg/epaint_default_fonts-0.31.1';
  const files = {
    ...FILES,
    [`${dir}/LICENSE-MIT`]: MIT('2018 Font Packager'),
    [`${dir}/fonts/OFL.txt`]: 'open font licence',
    [`${dir}/fonts/UFL.txt`]: 'ubuntu font licence',
    [`${dir}/fonts/Hack-Regular.txt`]: 'hack terms',
    [`${dir}/fonts/Hack-Regular.ttf`]: 'not text',
    [`${dir}/fonts/list_fonts.py`]: 'not text either',
  };
  const fonts = (model) => model.packages.find((p) => p.name === 'epaint_default_fonts');
  const whole = collect({ metadata: g, io: disk(files) });
  assert.deepEqual(whole.problems, []);
  assert.deepEqual(fonts(whole).texts.map((t) => t.file), ['LICENSE-MIT', 'fonts/Hack-Regular.txt', 'fonts/OFL.txt', 'fonts/UFL.txt']);

  const lacking = { ...files };
  delete lacking[`${dir}/fonts/UFL.txt`];
  const missing = collect({ metadata: g, io: disk(lacking) });
  assert.equal(missing.problems.length, 1);
  assert.match(missing.problems[0], /fonts\/UFL\.txt is not in the package/);

  // The fonts' licences do not cover the package's own code: with no text of
  // its own, it still needs one — and one standard text is no answer for a
  // package that is also under the fonts' licences.
  const codeless = { ...files, '/kept/standard.txt': APACHE };
  delete codeless[`${dir}/LICENSE-MIT`];
  const standardOnly = kept(codeless, { standard: [{ licence: 'Apache-2.0', file: 'standard.txt', from: 'y' }] });
  const stopped = collect({ metadata: g, supplements: standardOnly, io: disk(codeless) });
  assert.equal(stopped.problems.length, 1);
  assert.match(stopped.problems[0], /^epaint_default_fonts 0\.31\.1: published without a licence text/);

  // Which is what this repository keeps the package's texts for. The fonts'
  // own are still taken from the package.
  const withKept = { ...codeless, '/kept/egui/LICENSE-MIT': MIT('2018 Font Packager') };
  const named = kept(withKept, { texts: [{ dir: 'egui', from: 'https://example.org/egui', packages: ['epaint_default_fonts 0.31.1'] }] });
  const settled = collect({ metadata: g, supplements: named, io: disk(withKept) });
  assert.deepEqual(settled.problems, []);
  assert.deepEqual(fonts(settled).texts.map((t) => t.file), ['LICENSE-MIT', 'fonts/Hack-Regular.txt', 'fonts/OFL.txt', 'fonts/UFL.txt']);
  assert.equal(fonts(settled).supplied, 'https://example.org/egui');
});

test('a page of HTML becomes text, and what it kept preformatted is kept exactly', () => {
  const html = [
    '<!DOCTYPE html>',
    '<html><head><meta charset="UTF-8"><title>not shown</title><style>p { color: red }</style></head>',
    '<body>',
    '<h1>Copyright notices for   The Thing</h1>',
    '<h2 id="toc">Contents</h2>',
    '<ul>\n    <li><a href="#a">First &amp; foremost</a></li>\n    <li>Second</li>\n</ul>',
    '<p>Licensed under the <a href="http://example.org/a">Apache License</a> or the\n    <b>MIT</b> license, at your option.</p>',
    '<!-- a remark -->',
    '<h3>\u{1F4E6} hashbrown-0.15.2</h3>',
    '<p><b>License:</b> MIT OR Apache-2.0</p>',
    '<details><summary><code>LICENSE-MIT</code></summary><pre>',
    'Copyright (c) 2016 Someone &lt;someone@example.org&gt;',
    '',
    '   Permission is   hereby granted &amp;c.',
    '                </pre></details>',
    '<div style="border:1px solid black">\n  <p>\n  <b>File/Directory:</b> <code>library/core</code>\n  </p>\n</div>',
    '</body></html>',
  ].join('\n');
  assert.equal(
    htmlToText(html),
    [
      'Copyright notices for The Thing',
      '===============================',
      '',
      'Contents',
      '--------',
      '',
      '- First & foremost',
      '- Second',
      '',
      'Licensed under the Apache License or the',
      'MIT license, at your option.',
      '',
      '\u{1F4E6} hashbrown-0.15.2',
      '',
      'License: MIT OR Apache-2.0',
      '',
      'LICENSE-MIT',
      '',
      'Copyright (c) 2016 Someone <someone@example.org>',
      '',
      '   Permission is   hereby granted &c.',
      '',
      'File/Directory: library/core',
    ].join('\n')
  );
  // Escaped once is unescaped once.
  assert.equal(htmlToText('<p>a &amp;lt; b &#x27;c&#39; &#169; &unknown;</p>'), "a &lt; b 'c' \u00a9 &unknown;");
  assert.equal(htmlToText('<h2>R&amp;D &lt;notes&gt;</h2>'), 'R&D <notes>\n-----------');
  assert.equal(htmlToText(''), '');
});

test('the standard library is credited from the toolchain that built the program', () => {
  const rust = { version: '1.99.0 (abc 2026-01-01)', docs: '/rust/share/doc/rust' };
  const keptFiles = {
    '/kept/rust/COPYRIGHT': 'kept copyright',
    '/kept/rust/LICENSE-APACHE': APACHE,
    '/kept/rust/LICENSE-MIT': 'kept mit',
  };
  const index = { texts: [{ dir: 'rust', from: 'https://example.org/rust/tree/1.99.0', packages: ['rust-std'] }] };

  // A toolchain with the three files as plain text: its own are used.
  const plain = { ...FILES, ...keptFiles, '/rust/share/doc/rust/COPYRIGHT': 'rust copyright', '/rust/share/doc/rust/LICENSE-MIT': 'rust mit', '/rust/share/doc/rust/LICENSE-APACHE': APACHE };
  let model = collect({ metadata: graph(), supplements: kept(plain, index), rust, io: disk(plain) });
  assert.deepEqual(model.problems, []);
  assert.deepEqual(model.std.texts.map((t) => t.file), ['COPYRIGHT', 'LICENSE-APACHE', 'LICENSE-MIT']);
  assert.equal(model.std.texts[0].text, 'rust copyright');
  assert.equal(model.std.supplied, null);
  assert.equal(model.std.account, false);

  // One installed by rustup: HTML, and a folder of every licence the whole
  // toolchain touches, which is not what the standard library is under.
  const rustup = {
    ...FILES,
    ...keptFiles,
    '/rust/share/doc/rust/COPYRIGHT.html': '<h1>the whole toolchain</h1>',
    '/rust/share/doc/rust/COPYRIGHT-library.html': '<h1>Copyright notices for The Rust Standard Library</h1><h3>hashbrown-0.15.2</h3><pre>\nCopyright (c) 2016 Amanieu\n</pre>',
    '/rust/share/doc/rust/README.md': 'readme',
    '/rust/share/doc/rust/licenses/GPL-2.0-only.txt': 'not the standard library',
  };
  model = collect({ metadata: graph(), supplements: kept(rustup, index), rust, io: disk(rustup) });
  assert.deepEqual(model.problems, []);
  assert.deepEqual(model.std.texts.map((t) => t.file), ['COPYRIGHT', 'LICENSE-APACHE', 'LICENSE-MIT', 'COPYRIGHT-library.html, as plain text']);
  assert.equal(model.std.texts[0].text, 'kept copyright');
  assert.equal(model.std.supplied, 'https://example.org/rust/tree/1.99.0');
  assert.equal(model.std.account, true);
  assert.match(model.std.texts[3].text, /^Copyright notices for The Rust Standard Library\n=+\n\nhashbrown-0\.15\.2\n\nCopyright \(c\) 2016 Amanieu$/);
  assert.ok(!model.std.texts.some((t) => t.text.includes('not the standard library')));
  const text = render(model, { version: '1.2.3', target: 'x86_64-pc-windows-msvc' }).replace(/\r\n/g, '\n');
  assert.match(flowed(text), / 3 packages, and the Rust standard library\. Some of them only take part in building the program /);
  assert.match(text, /\nThe Rust standard library 1\.99\.0 \(abc 2026-01-01\)\n {4}licence: {2}MIT OR Apache-2\.0\n {4}source: {3}https:\/\/github\.com\/rust-lang\/rust\n {4}texts: {4}1, 2, 3, 4\n {4}The toolchain carries its licence as a web page\. The plain text here was taken\n {4}from https:\/\/example\.org\/rust\/tree\/1\.99\.0\n {4}The last of its texts is the Rust project's own account/);
  assert.match(report(model, 1), /the Rust standard library \(1\.99\.0 \(abc 2026-01-01\)\): texts from native\/notices; and its COPYRIGHT-library\.html/);

  // Neither: that is for a person to settle.
  model = collect({ metadata: graph(), rust: { version: '1.99.0', docs: '/nowhere' }, io: disk(FILES) });
  assert.equal(model.problems.length, 1);
  assert.match(model.problems[0], /Rust toolchain has no licence texts/);
});

// A paragraph's line breaks are layout. What it says is tested without them.
const flowed = (text) => text.replace(/\r\n/g, '\n').replace(/\n(?!\n)/g, ' ');

test('a paragraph is broken into lines between words, and never inside one', () => {
  assert.deepEqual(wrap('one two three', 7), ['one two', 'three']);
  assert.deepEqual(wrap('one two three', 8), ['one two', 'three']);
  assert.deepEqual(wrap('one two three', 13), ['one two three']);
  assert.deepEqual(wrap('  one \n two  ', 80), ['one two'], 'the spacing it came with is not kept');
  assert.deepEqual(wrap('a https://example.org/a/very/long/address b', 10), ['a', 'https://example.org/a/very/long/address', 'b']);
  assert.deepEqual(wrap('', 10), []);
});

test('with the record of what cargo compiled, the list is exactly that', () => {
  // What `cargo build --message-format=json` prints: an object a line, among
  // other lines. A package's build script and the package are two artifacts.
  const output = [
    '{"reason":"compiler-artifact","package_id":"gen@0.1.0","target":{"kind":["lib"]},"fresh":true}',
    '{"reason":"build-script-executed","package_id":"never-compiled@1.0.0"}',
    '{"reason":"compiler-artifact","package_id":"toolkit@0.3.0","target":{"kind":["custom-build"]}}',
    '{"reason":"compiler-artifact","package_id":"toolkit@0.3.0","target":{"kind":["lib"]}}',
    '{"reason":"compiler-message","package_id":"shared@2.0.0","message":{}}',
    '{"reason":"compiler-artifact","package_id":"app@1.0.0","target":{"kind":["bin"]}}',
    '   Compiling something that is not JSON',
    '{"reason":"compiler-artifact" this line was cut short',
    '{"reason":"build-finished","success":true}',
    '',
  ].join('\n');
  const only = compiledPackages(output);
  assert.deepEqual([...only].sort(), ['app@1.0.0', 'gen@0.1.0', 'toolkit@0.3.0']);
  assert.equal(compiledPackages('').size, 0);
  // Windows line endings do not hide a line.
  assert.equal(compiledPackages(output.replace(/\n/g, '\r\n')).size, 3);

  // `shared` is in the graph and was not compiled: it is not listed. Nor is
  // anything of ours, compiled or not.
  const model = collect({ metadata: graph(), only, io: disk(FILES) });
  assert.deepEqual(model.problems, []);
  assert.deepEqual(model.packages.map((p) => p.name), ['gen', 'toolkit']);
  assert.equal(model.exact, true);
  assert.equal(report(model, 1).split('\n')[1], '  listed: the packages cargo compiled for the release build');
  const exact = render(model, { version: '1.0.0', target: 'x86_64-pc-windows-msvc' }).replace(/\r\n/g, '\n');
  assert.match(flowed(exact), / from the build's own record of the packages it compiled for x86_64-pc-windows-msvc: 2 packages\. /);
  // Without the record, the file says what its list is: possibly too long.
  const reached = collect({ metadata: graph(), io: disk(FILES) });
  assert.equal(reached.exact, false);
  assert.equal(report(reached, 1).split('\n')[1], '  listed: every package the dependency graph can reach, compiled or not');
  const loose = render(reached, { version: '1.0.0' }).replace(/\r\n/g, '\n');
  assert.match(flowed(loose), / from the list of packages the build can draw on, which may name more than it used: 3 packages\. /);
  // No line of that paragraph is wider than the rules of the file.
  for (const line of exact.split('\n').slice(0, 20)) assert.ok(line.length <= 78, line);

  // The two answers come from one cargo. If they stop naming packages the
  // same way, the list would come up short without a word; so it is said.
  const stranger = collect({ metadata: graph(), only: new Set(['gen@0.1.0', 'registry+https://example#gen@0.1.0']), io: disk(FILES) });
  assert.equal(stranger.problems.length, 1);
  assert.match(stranger.problems[0], /^cargo compiled 1 package\(s\) that its own description of the build does not name/);
});

test('a text shared by several packages is printed once, with every package it is for', () => {
  const model = collect({ metadata: graph(), rust: null, io: disk(FILES) });
  const text = render(model, { version: '1.2.3', target: 'x86_64-pc-windows-msvc' });
  assert.ok(text.startsWith('Third-party software in Sift 1.2.3\r\n'));
  assert.ok(!/[^\r]\n/.test(text), 'every line ends the way Windows ends lines');
  const plain = text.replace(/\r\n/g, '\n');
  assert.equal(plain.split('Apache License\n').length - 1, 1, 'the shared text appears once');
  assert.match(plain, /Text 2 of 4, for:\n {4}shared 2\.0\.0 \(license-apache-2\.0\)\n {4}toolkit 0\.3\.0 \(LICENSE-APACHE\)\n/);
  // Two MIT texts with different names in them are two texts.
  assert.ok(plain.includes('Copyright (c) 2019 Shared Authors'));
  assert.ok(plain.includes('Copyright (c) 2020 Toolkit Authors'));
  // Each package says which texts are its own.
  assert.match(plain, /\nshared 2\.0\.0\n {4}licence: {2}MIT OR Apache-2\.0\n {4}source: {3}https:\/\/example\.org\/shared\n {4}texts: {4}2, 3\n/);
  assert.match(flowed(plain), / 3 packages\. Some of them only take part in building the program and leave nothing in it; /);
  // What only tests use is nowhere in it.
  assert.ok(!plain.includes('harness') && !plain.includes('test-only terms'));
  // Rendering twice gives the same bytes.
  assert.equal(render(collect({ metadata: graph(), rust: null, io: disk(FILES) }), { version: '1.2.3', target: 'x86_64-pc-windows-msvc' }), text);
});

test('the file says what the setup program is, and that its own notices are not here', () => {
  // Since 1.8.0 the setup program, and the Uninstall.exe beside sift.exe, are
  // CrimsonInstall: not built from Sift, so not in cargo's record of the build.
  const setup = setupProgram();
  const pin = JSON.parse(fs.readFileSync('native/crimsoninstall.json', 'utf8')).crimsoninstall;
  assert.deepEqual(setup, { name: 'CrimsonInstall', version: pin.version, source: 'https://github.com/SeanShaffer88/CrimsonInstall' });
  // A checkout from before there was a pin has a setup program built from
  // Sift's own crates, which the list covers: nothing is said.
  assert.equal(setupProgram(path.join('test', 'no-such-checkout')), null);

  const model = collect({ metadata: graph(), rust: null, io: disk(FILES) });
  const without = render(model, { version: '1.2.3' });
  assert.ok(!without.includes('CrimsonInstall'));
  const text = render(model, { version: '1.2.3', setup }).replace(/\r\n/g, '\n');
  const said = text.replace(/\n/g, ' ');
  assert.ok(said.includes(`They are CrimsonInstall ${pin.version} (https://github.com/SeanShaffer88/CrimsonInstall), also the work of Sean Shaffer and under the MIT License.`));
  assert.ok(said.includes('Its release does not carry a list of what it was built from.'));
  // This graph has no windows-sys in it, so the file must not point below for it.
  assert.ok(said.includes('each of which may be used under the MIT License or the Apache License 2.0'));
  assert.ok(!said.includes('both of which are listed below'));
  assert.ok(said.includes('The notice of that runtime is not reproduced in this file.'));
  // And nothing else moved: the paragraph is the whole difference.
  const lines = (t) => t.replace(/\r\n/g, '\n').split('\n');
  const added = lines(text).filter((line) => !lines(without).includes(line));
  assert.ok(added.length >= 5 && added.length <= 9, `${added.length} lines added`);
  assert.ok(added.every((line) => line.length <= 80), 'the paragraph is wrapped like the rest');
});

test('the report counts what was found and repeats every problem', () => {
  const model = collect({ metadata: graph(), io: disk(without('gen')) });
  const lines = report(model, 1234).split('\n');
  assert.equal(lines[0], 'third-party notices: 3 packages, 3 distinct licence texts, 1234 bytes');
  assert.ok(lines.includes('     2  MIT OR Apache-2.0'));
  assert.ok(lines.includes('     1  Zlib'));
  assert.equal(lines.filter((l) => l.startsWith('PROBLEM: ')).length, 1);
});

// ------------------------------------------------- the texts kept in this repo

const NOTICES = path.join('native', 'notices');

test('every kept licence text is named in the index, and every package named is one the build uses', () => {
  const index = JSON.parse(fs.readFileSync(path.join(NOTICES, 'index.json'), 'utf8'));
  const lock = fs.readFileSync(path.join('native', 'Cargo.lock'), 'utf8');
  const locked = new Set([...lock.matchAll(/\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"/g)].map((m) => `${m[1]} ${m[2]}`));
  const dirs = new Set();
  const seen = new Set();
  assert.ok(index.texts.length > 0);
  for (const entry of index.texts) {
    assert.match(entry.dir, /^[A-Za-z0-9._-]+$/, 'a folder name, not a path');
    assert.ok(!dirs.has(entry.dir), `${entry.dir} is listed twice`);
    dirs.add(entry.dir);
    assert.match(entry.from, /^https:\/\//, `${entry.dir}: where the texts came from`);
    const files = fs.readdirSync(path.join(NOTICES, entry.dir));
    assert.ok(files.some((f) => /^(licen[cs]e|copying|notice|copyright|unlicense)/i.test(f)), `${entry.dir} holds no licence file`);
    for (const f of files) {
      assert.ok(fs.statSync(path.join(NOTICES, entry.dir, f)).size > 0, `${entry.dir}/${f} is empty`);
    }
    assert.ok(entry.packages.length > 0, `${entry.dir} is for no package`);
    for (const name of entry.packages) {
      assert.ok(!seen.has(name), `${name} is named twice`);
      seen.add(name);
      // The standard library is in no lockfile.
      if (name === 'rust-std') continue;
      // A text for a version the build no longer uses is a text nobody is
      // checking: it goes when the dependency moves on.
      assert.ok(locked.has(name), `${name} is not in native/Cargo.lock`);
    }
  }
  // Only a licence whose text is the same for everyone, with no author's name
  // in it, can have a standard text. MIT, BSD, ISC and Zlib each open with a
  // copyright line that only the package can supply, and must never be here.
  const sameForEveryone = {
    'Apache-2.0': [/Apache License\s+Version 2\.0, January 2004/, /END OF TERMS AND CONDITIONS/],
    'CC0-1.0': [/CC0 1\.0 Universal/, /Statement of Purpose/, /Public License Fallback/],
  };
  for (const entry of index.standard) {
    assert.equal(path.dirname(entry.file), 'standard', `${entry.file}: standard texts live in standard/`);
    dirs.add('standard');
    assert.match(entry.from, /^https:\/\//);
    assert.ok(entry.licence in sameForEveryone, `${entry.licence} is not a licence with one text for every project`);
    const text = fs.readFileSync(path.join(NOTICES, entry.file), 'utf8');
    for (const part of sameForEveryone[entry.licence]) assert.match(text, part, entry.licence);
    assert.ok(!/^\s*Copyright \(c\) \d{4}/im.test(text), `${entry.file} names a copyright holder`);
  }
  const onDisk = fs.readdirSync(NOTICES).filter((f) => fs.statSync(path.join(NOTICES, f)).isDirectory());
  assert.deepEqual(onDisk.sort(), [...dirs].sort(), 'a folder here that the index does not name is never used');
  // And the generator reads it the same way.
  const supplements = readSupplements(NOTICES);
  assert.deepEqual([...supplements.byPackage.keys()].sort(), [...seen].sort());
  assert.deepEqual(supplements.standard.map((s) => s.licence), ['Apache-2.0', 'CC0-1.0']);
  assert.ok(supplements.byPackage.has('rust-std'), 'the standard library has texts to fall back on');
});
