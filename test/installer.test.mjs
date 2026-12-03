// The setup program is not built here any more. It is CrimsonInstall, a
// release pinned in native/crimsoninstall.json, with Sift packed into it as
// native/installer.toml describes. Packing it and installing with it happen on
// Windows, in CI (.github/scripts/build-installer.ps1, check-installer.ps1).
// What can be held on any machine is held here:
//
//   * the pin names one file, completely: a version, where it is, how long it
//     is and its SHA-256;
//   * the description of Sift says what the documents say, in the words
//     CrimsonInstall understands, and points at files that exist;
//   * the four places that spell the setup program's file name spell it alike;
//   * the script that publishes a release does so with both installers and
//     their sums, and does not while the pinned CrimsonInstall has a fault
//     that blocks one.
//
// The last is the release path, which until now ran only when a release was
// made. It is run here against a stand-in for `gh`.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';

const read = (file) => fs.readFileSync(file, 'utf8');
const current = JSON.parse(read('package.json')).version;
const pins = JSON.parse(read('native/crimsoninstall.json'));
const SETUP = `Sift-v${current}-x64-Setup.exe`;
// The name the PortableApps.com Installer gives what it builds:
// <AppID>_<version>.paf.exe, the version as written — three parts. The
// four-part PackageVersion is what paf-tree derives and reports, not the
// file's name: the first workflow run that built one (run 47045573719) had
// paf-tree report the padded name while the file on disk was this one.
const PAF = `SiftPortable_${current}.paf.exe`;

// CrimsonInstall's format: flat `key = value` lines, `#` comments, strings in
// double quotes, and [sections] — Sift uses one, [paf], whose keys land in a
// nested object here so they cannot be mistaken for the flat ones.
function manifest() {
  const out = {};
  let section = out;
  for (const raw of read('native/installer.toml').split('\n')) {
    const line = raw.trim();
    if (!line || line.startsWith('#')) continue;
    const head = /^\[([a-z]+)\]$/.exec(line);
    if (head) {
      assert.ok(!(head[1] in out), `native/installer.toml: [${head[1]}] is set twice`);
      section = out[head[1]] = {};
      continue;
    }
    const m = /^([a-z_]+) = (.*)$/.exec(line);
    assert.ok(m, `native/installer.toml: not a key = value line: ${raw}`);
    assert.ok(!(m[1] in section), `native/installer.toml: ${m[1]} is set twice`);
    const v = m[2];
    section[m[1]] = /^".*"$/.test(v) ? v.slice(1, -1) : v === 'true' ? true : v === 'false' ? false : Number(v);
    assert.ok(typeof section[m[1]] !== 'number' || Number.isInteger(section[m[1]]), `native/installer.toml: ${m[1]} = ${v} is not a string, a boolean or a whole number`);
  }
  return out;
}

test('the pinned CrimsonInstall is one file, named completely', () => {
  const pin = pins.crimsoninstall;
  assert.match(pin.version, /^\d+\.\d+\.\d+$/);
  assert.equal(pin.tag, `v${pin.version}`);
  assert.match(pin.commit, /^[0-9a-f]{40}$/);
  assert.equal(pin.asset, `CrimsonInstall-v${pin.version}-x64-Setup.exe`);
  assert.equal(pin.url, `https://github.com/SeanShaffer88/CrimsonInstall/releases/download/${pin.tag}/${pin.asset}`);
  assert.ok(Number.isInteger(pin.size) && pin.size > 100_000, 'its size, in bytes');
  // Lower case, as build-installer.ps1 compares it.
  assert.match(pin.sha256, /^[0-9a-f]{64}$/);

  const pac = pins.portableapps_installer;
  assert.match(pac.version, /^\d+\.\d+\.\d+$/);
  assert.equal(pac.asset, `PortableApps.comInstaller_${pac.version}.paf.exe`);
  assert.equal(pac.url, `https://download2.portableapps.com/portableapps/PortableApps.comInstaller/${pac.asset}`,
    'the official mirror portableapps.com\'s own download redirect points at');
  assert.ok(Number.isInteger(pac.size) && pac.size > 1_000_000, 'its size, in bytes');
  assert.match(pac.sha256, /^[0-9a-f]{64}$/);
  assert.ok(typeof pac.note === 'string' && pac.note.length > 40, 'why this version, and how the pin was made');

  const old = pins.previous_setup;
  assert.match(old.version, /^\d+\.\d+\.\d+$/);
  assert.equal(old.asset, `Sift-Setup-${old.version}-x64.exe`, 'the name the old setup program had');
  assert.equal(old.url, `https://github.com/SeanShaffer88/Sift-File-Manager/releases/download/v${old.version}/${old.asset}`);
  assert.ok(Number.isInteger(old.size) && old.size > 1_000_000);
  assert.match(old.sha256, /^[0-9a-f]{64}$/);
});

test('a known fault of the setup program says what it is, and whether it blocks a release', () => {
  const defects = pins.crimsoninstall.known_defects ?? [];
  assert.ok(Array.isArray(defects));
  const ids = new Set();
  for (const d of defects) {
    assert.match(d.id, /^[a-z][a-z0-9-]+$/, 'an id that check-installer.ps1 can name');
    assert.ok(!ids.has(d.id), `${d.id} is listed twice`);
    ids.add(d.id);
    assert.equal(typeof d.blocks_release, 'boolean', `${d.id}: blocks_release is true or false`);
    assert.ok(typeof d.what === 'string' && d.what.length > 40, `${d.id}: what it does, in a sentence`);
    // A fault is listed because it was seen. check-installer.ps1 fails when a
    // listed fault does not happen, so each id must be one it looks for.
    assert.ok(read('.github/scripts/check-installer.ps1').includes(`"${d.id}"`), `check-installer.ps1 does not look for ${d.id}`);
  }
});

test('the description of Sift is one CrimsonInstall can read, and says what Sift is', () => {
  const m = manifest();
  // Every key CrimsonInstall 0.8.1 knows (docs/AI_PACKAGING.md there). It does
  // not refuse a key it does not know: a misspelt one would be ignored, and
  // the default would be used without a word.
  const known = new Set([
    'program_name', 'version', 'tagline', 'exe_name', 'publisher', 'license_file', 'default_scope',
    'show_autostart', 'show_tray', 'show_minimized', 'built_by', 'window_title', 'icon_file',
    'install_dir_name', 'default_desktop', 'default_start_menu', 'default_autostart', 'default_tray',
    'default_minimized', 'min_windows_build', 'success_message', 'failure_message', 'compression',
  ]);
  for (const key of Object.keys(m)) {
    if (key === 'paf') continue; // a section, held by the test below
    assert.ok(known.has(key), `native/installer.toml: ${key} is not a key CrimsonInstall knows`);
  }

  assert.equal(m.program_name, 'Sift');
  assert.equal(m.version, current, 'node tools/set-version.mjs writes it');
  assert.equal(m.exe_name, 'sift.exe', 'the name the build gives the program, and the payload carries');
  assert.equal(m.publisher, 'Sean Shaffer');
  // For the person running it, without administrator rights, in the folder
  // every release has used: the documents say so.
  assert.equal(m.default_scope, 'user');
  assert.equal(m.install_dir_name ?? m.program_name, 'Sift');
  assert.equal(m.default_start_menu, true);
  assert.equal(m.default_desktop, false);
  assert.equal(m.compression, 'deflate');
  assert.ok(m.min_windows_build >= 10240, 'Windows 10 or later');
  // Paths are relative to the manifest.
  for (const key of ['license_file', 'icon_file']) {
    const file = path.join('native', m[key]);
    assert.ok(fs.existsSync(file), `native/installer.toml: ${key} = ${m[key]}, and ${file} does not exist`);
  }
  assert.equal(read(path.join('native', m.license_file)), read('LICENSE'), 'the licence the setup program shows is Sift\'s');
});

test('the portable form of Sift is described in the same manifest', () => {
  const paf = manifest().paf;
  assert.ok(paf, 'native/installer.toml has no [paf] section');
  // Every key CrimsonInstall's paf-tree knows (docs/AI_PACKAGING.md there).
  const known = new Set([
    'name', 'appid', 'base_app_name', 'category', 'description', 'homepage', 'language',
    'shareable', 'open_source', 'freeware', 'commercial_use', 'package_version', 'start',
    'close_exe', 'close_name',
  ]);
  for (const key of Object.keys(paf)) assert.ok(known.has(key), `native/installer.toml [paf]: ${key} is not a key paf-tree knows`);

  assert.equal(paf.name, 'Sift Portable');
  assert.equal(paf.appid, 'SiftPortable', 'the tree folder and the .paf.exe are named after it');
  assert.equal(paf.base_app_name, 'Sift', 'the payload lands in App\\Sift, as the setup program installs it');
  assert.equal(paf.category, 'Utilities');
  assert.equal(paf.description, 'A file manager that never freezes', 'the tagline, as the flat part of the manifest says it');
  assert.equal(paf.homepage, 'https://github.com/SeanShaffer88/Sift-File-Manager');
  assert.equal(paf.language, 'Multilingual');
  // Sift is MIT: it may be shared, it is open source and freeware, and it may
  // be used commercially. The flags say so, honestly.
  for (const key of ['shareable', 'open_source', 'freeware', 'commercial_use']) {
    assert.equal(paf[key], true, `[paf] ${key}`);
  }
  // Not written: paf-tree derives it from version by padding to four parts,
  // and tools/set-version.mjs writes version in one place only. A written
  // package_version would be left behind at the next version.
  assert.ok(!('package_version' in paf), '[paf] package_version is derived, not written');
});

test('the setup program has one name, in every place that spells it', () => {
  // CrimsonInstall's: <Name>-v<Version>-x64-Setup.exe. Four scripts and the
  // workflow each have to find the file; one of them spelling it differently
  // is found out when a release is being made, at the last step.
  assert.ok(read('.github/scripts/build-installer.ps1').includes('"Sift-v{0}-x64-Setup.exe" -f $version'));
  assert.ok(read('.github/scripts/check-installer.ps1').includes('-Filter "Sift-v*-x64-Setup.exe"'));
  assert.ok(read('.github/scripts/publish-release.sh').includes('asset="$dir/Sift-v$version-x64-Setup.exe"'));
  const workflow = read('.github/workflows/native.yml');
  assert.ok(workflow.includes('native/target/installer/Sift-v*-x64-Setup.exe'));
  assert.ok(workflow.includes('native/target/installer/SHA256SUMS.txt'));
  assert.ok(!/Sift-Setup-[*$<{]/.test(workflow), 'the workflow still looks for the old name somewhere');
});

test('the portable installer has one name, in every place that spells it', () => {
  // <AppID>_<version>.paf.exe, the version as written. The builder names
  // it, so the scripts that build and publish it take the file that is in
  // the folder rather than spelling a name: the first workflow run that
  // built one (run 47045573719) proved the padded name paf-tree reports is
  // not the file's name. The four places below are the disk-is-authority
  // rule, as with the setup program above.
  assert.ok(read('.github/scripts/build-paf.ps1').includes('SiftPortable_*.paf.exe'), 'the produced file is found on disk');
  assert.ok(read('.github/scripts/build-paf.ps1').includes('$pafName = "SiftPortable_{0}.paf.exe" -f $Version'), 'the expected name is the three-part one');
  assert.ok(!read('.github/scripts/build-paf.ps1').includes('$pafName = "SiftPortable_{0}.paf.exe" -f $padded'), 'the padded name is never the file\'s name');
  assert.ok(read('.github/scripts/publish-release.sh').includes('SiftPortable_*.paf.exe'), 'the release takes the file that is in the folder');
  assert.ok(!read('.github/scripts/publish-release.sh').includes('SiftPortable_$version.0.paf.exe'), 'the padded name is not assumed');
  const workflow = read('.github/workflows/native.yml');
  assert.ok(workflow.includes('native/target/installer/SiftPortable_*.paf.exe'));
  assert.ok(workflow.includes('native/target/installer-earlier/SiftPortable_*.paf.exe'));
  assert.ok(!workflow.includes('.0.paf.exe'), 'the workflow never spells the padded name');
});

// ---- the script that publishes --------------------------------------------

// A stand-in for `gh`, as far as publish-release.sh uses it. It keeps the
// release it has been told about in a file, and writes every call down.
const FAKE_GH = `#!/usr/bin/env node
const fs = require('fs');
const path = require('path');
const dir = process.env.FAKE_GH_STATE;
const file = path.join(dir, 'release.json');
const args = process.argv.slice(2);
fs.appendFileSync(path.join(dir, 'calls'), args.join(' ') + '\\n');
const load = () => (fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, 'utf8')) : null);
const save = (r) => fs.writeFileSync(file, JSON.stringify(r));
const attach = (r, names) => {
  for (const f of names) {
    r.assets = r.assets.filter((a) => a.name !== path.basename(f));
    r.assets.push({ name: path.basename(f), size: fs.statSync(f).size, state: 'uploaded' });
  }
};
const files = () => args.slice(3).filter((a, i, all) => !a.startsWith('--') && !['--repo', '--title', '--notes-file'].includes(all[i - 1]));
if (args[0] !== 'release') process.exit(2);
const release = load();
if (args[1] === 'view') {
  if (!release) process.exit(1);
  const jq = args.includes('--jq') ? args[args.indexOf('--jq') + 1] : '';
  const named = /select\\(\\.name == "([^"]+)"\\)/.exec(jq);
  if (named) {
    const a = release.assets.find((x) => x.name === named[1]);
    if (a) console.log(a.size + ' ' + a.state);
  } else if (jq === '.isDraft') {
    console.log(String(release.isDraft));
  } else {
    console.log(JSON.stringify(release));
  }
} else if (args[1] === 'create') {
  if (release) process.exit(1);
  const made = { tag: args[2], isDraft: args.includes('--draft'), assets: [] };
  attach(made, files());
  save(made);
} else if (args[1] === 'upload') {
  if (!release) process.exit(1);
  attach(release, files());
  save(release);
} else if (args[1] === 'edit') {
  if (!release) process.exit(1);
  if (args.includes('--draft=false')) release.isDraft = false;
  save(release);
} else {
  process.exit(2);
}
`;

function publish({ defects, sums, sumsMode, existing, pafName = PAF, extraPaf } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-publish-'));
  const bin = path.join(dir, 'bin');
  const dist = path.join(dir, 'dist');
  const state = path.join(dir, 'state');
  for (const d of [bin, dist, state]) fs.mkdirSync(d);
  fs.writeFileSync(path.join(bin, 'gh'), FAKE_GH, { mode: 0o755 });
  const setup = Buffer.concat([Buffer.from('MZ'), crypto.randomBytes(4096)]);
  fs.writeFileSync(path.join(dist, SETUP), setup);
  const sum = crypto.createHash('sha256').update(setup).digest('hex');
  const pafFile = Buffer.concat([Buffer.from('MZ'), crypto.randomBytes(2048)]);
  fs.writeFileSync(path.join(dist, pafName), pafFile);
  const pafSum = crypto.createHash('sha256').update(pafFile).digest('hex');
  if (extraPaf) fs.writeFileSync(path.join(dist, extraPaf), Buffer.concat([Buffer.from('MZ'), crypto.randomBytes(1024)]));
  const byMode = {
    'setup-only': `${sum}  ${SETUP}\n`,
    'wrong-paf': `${sum}  ${SETUP}\n${'0'.repeat(64)}  ${pafName}\n`,
  };
  fs.writeFileSync(path.join(dist, 'SHA256SUMS.txt'), sums ?? byMode[sumsMode] ?? `${sum}  ${SETUP}\n${pafSum}  ${pafName}\n`);
  const pin = structuredClone(pins);
  pin.crimsoninstall.known_defects = defects ?? [];
  fs.writeFileSync(path.join(dir, 'pin.json'), JSON.stringify(pin));
  if (existing) fs.writeFileSync(path.join(state, 'release.json'), JSON.stringify(existing));
  const run = spawnSync('bash', ['.github/scripts/publish-release.sh', dist], {
    encoding: 'utf8',
    env: {
      ...process.env,
      PATH: `${bin}${path.delimiter}${process.env.PATH}`,
      FAKE_GH_STATE: state,
      GITHUB_REPOSITORY: 'someone/sift',
      GITHUB_REF: `refs/tags/v${current}`,
      INSTALLER_FOR: '',
      SIFT_INSTALLER_PIN: path.join(dir, 'pin.json'),
    },
  });
  const calls = fs.existsSync(path.join(state, 'calls')) ? read(path.join(state, 'calls')).trim().split('\n') : [];
  const release = fs.existsSync(path.join(state, 'release.json')) ? JSON.parse(read(path.join(state, 'release.json'))) : null;
  fs.rmSync(dir, { recursive: true, force: true });
  return { code: run.status, out: run.stdout + run.stderr, calls, release, sum, size: setup.length, pafSum, pafSize: pafFile.length };
}

const onWindows = process.platform === 'win32' ? 'publish-release.sh is run by CI on Linux' : false;

test('a release is published with both installers and their sums, as a draft first', { skip: onWindows }, () => {
  const r = publish();
  assert.equal(r.code, 0, r.out);
  const writes = r.calls.filter((c) => !c.startsWith('release view'));
  assert.equal(writes.length, 2, r.calls.join('\n'));
  assert.match(writes[0], new RegExp(`^release create v${current} \\S*${SETUP.replaceAll('.', '\\.')} \\S*${PAF.replaceAll('.', '\\.')} \\S*SHA256SUMS\\.txt .*--draft --verify-tag --title Sift ${current} --notes-file docs/releases/${current}\\.md$`));
  assert.equal(writes[1], `release edit v${current} --repo someone/sift --draft=false`);
  assert.equal(r.release.isDraft, false);
  assert.deepEqual(r.release.assets.map((a) => a.name).sort(), ['SHA256SUMS.txt', SETUP, PAF].sort());
  assert.match(r.out, new RegExp(`OK: v${current} is published with ${SETUP.replaceAll('.', '\\.')} \\(${r.size} bytes, sha256 ${r.sum}\\) and ${PAF.replaceAll('.', '\\.')} \\(${r.pafSize} bytes, sha256 ${r.pafSum}\\)`));
});

test('no release is made while the setup program has a fault that blocks one', { skip: onWindows }, () => {
  const fault = { id: 'made-up-fault', blocks_release: true, what: 'It installs Sift upside down.' };
  const r = publish({ defects: [fault] });
  assert.equal(r.code, 1, r.out);
  assert.match(r.out, /no release is made with a setup program that has this fault/);
  assert.match(r.out, /made-up-fault: It installs Sift upside down\./);
  assert.deepEqual(r.calls, [], 'gh was not asked for anything');
  assert.equal(r.release, null);

  // A fault that is written down and does not block is not in the way.
  const mild = publish({ defects: [{ ...fault, blocks_release: false }] });
  assert.equal(mild.code, 0, mild.out);
  assert.equal(mild.release.isDraft, false);
  // It is said all the same: the log of a release names what it went out with.
  assert.match(mild.out, /released with a known fault of the setup program: CrimsonInstall \S+, made-up-fault: It installs Sift upside down\./);
});

test('the sums must be about the files being published', { skip: onWindows }, () => {
  const other = `${'0'.repeat(64)}  ${SETUP}\n`;
  const r = publish({ sums: other });
  assert.equal(r.code, 1, r.out);
  assert.match(r.out, /SHA256SUMS\.txt says/);
  assert.deepEqual(r.calls, []);

  // One right line is not enough either: the portable installer's line must
  // be there, and about the portable installer being published.
  for (const sumsMode of ['setup-only', 'wrong-paf']) {
    const r2 = publish({ sumsMode });
    assert.equal(r2.code, 1, r2.out);
    assert.match(r2.out, /SHA256SUMS\.txt says/);
    assert.deepEqual(r2.calls, []);
  }
});

test('the portable installer is the one file in the folder, whatever its version part', { skip: onWindows }, () => {
  // The bug run 47045573719 caught: paf-tree reports the padded name
  // (SiftPortable_1.9.0.0.paf.exe) while the builder makes the three-part
  // one. The release must take the file that is there, not a name spelled
  // in the script — so a folder holding the padded name is published too,
  // under that name, and the sums are about that file.
  const padded = `SiftPortable_${current}.0.paf.exe`;
  const r = publish({ pafName: padded });
  assert.equal(r.code, 0, r.out);
  assert.deepEqual(r.release.assets.map((a) => a.name).sort(), ['SHA256SUMS.txt', SETUP, padded].sort());
  assert.match(r.out, new RegExp(`and ${padded.replaceAll('.', '\\.')} \\(${r.pafSize} bytes, sha256 ${r.pafSum}\\)`));
});

test('two portable installers in the folder is refused', { skip: onWindows }, () => {
  // One file is the authority; two is a folder nobody can say which of, so
  // nothing is published and gh is not asked for anything.
  const r = publish({ extraPaf: `SiftPortable_${current}.0.paf.exe` });
  assert.equal(r.code, 1, r.out);
  assert.match(r.out, /exactly one portable installer/);
  assert.deepEqual(r.calls, []);
  assert.equal(r.release, null);
});

test('a release that exists already is given the files, and published if it was a draft', { skip: onWindows }, () => {
  const r = publish({ existing: { tag: `v${current}`, isDraft: true, assets: [{ name: 'notes.txt', size: 3, state: 'uploaded' }] } });
  assert.equal(r.code, 0, r.out);
  const writes = r.calls.filter((c) => !c.startsWith('release view'));
  assert.match(writes[0], /^release upload v\S+ \S+-Setup\.exe \S+\.paf\.exe \S+SHA256SUMS\.txt --repo someone\/sift --clobber$/);
  assert.equal(writes[1], `release edit v${current} --repo someone/sift --draft=false`);
  assert.deepEqual(r.release.assets.map((a) => a.name).sort(), ['SHA256SUMS.txt', SETUP, PAF, 'notes.txt'].sort());
});

test('what is pinned today', () => {
  // Not a rule; a sentence that has to be changed by hand when the pin moves,
  // so that moving it is noticed: the documents name this version too.
  // A fault is in the documents whether or not it blocks a release, and in
  // the notes of the release that goes out with it.
  const known = (pins.crimsoninstall.known_defects ?? []).map((d) => d.id);
  for (const doc of ['README.md', 'docs/NATIVE.md', 'native/README.md', `docs/releases/${current}.md`]) {
    assert.ok(read(doc).includes(`CrimsonInstall ${pins.crimsoninstall.version}`), `${doc} does not name CrimsonInstall ${pins.crimsoninstall.version}`);
  }
  for (const id of known) {
    assert.ok(read('docs/NATIVE.md').includes(id), `docs/NATIVE.md does not mention the fault ${id}`);
  }
  if (known.includes('uninstaller-forgets-its-name')) {
    assert.match(read(`docs/releases/${current}.md`), /leaves \*Sift\* in Installed apps/, 'the release notes say what removing Sift leaves behind');
    assert.match(read(`docs/releases/${current}.md`), /--uninstall`/, 'and how to finish');
  }
});
