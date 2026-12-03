// A release is one number. The tag, the setup program's file name, the entry in
// Windows' list of installed apps, `sift --version` and the browser shell all
// show it, and it is written in six files because two build systems and their
// lockfiles each keep a copy, and so does the description the setup program is
// packed from. tools/set-version.mjs writes all six; this is what notices when
// one was changed by hand — before a release is built from the disagreement
// rather than after.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { PLACES, VERSION_SHAPE, readVersions, setVersion } from '../tools/set-version.mjs';

const current = JSON.parse(fs.readFileSync('package.json', 'utf8')).version;

test('the version is three numbers, and is the same in every place it is written', () => {
  assert.match(current, VERSION_SHAPE);
  for (const place of readVersions('.')) {
    assert.ok(place.versions.length > 0, `${place.file} has no version in it`);
    for (const v of place.versions) {
      assert.equal(v, current, `${place.file} says ${v}; package.json says ${current}. Run: node tools/set-version.mjs ${current}`);
    }
  }
});

test('every one of our packages is in a lockfile, at this version', () => {
  // The lockfiles are checked package by package: one left behind is exactly
  // what a hand edit produces, and CI builds with --locked.
  const count = (file) => readVersions('.').find((p) => p.file === file).versions.length;
  const members = (file) => {
    const text = fs.readFileSync(file, 'utf8');
    return /^members = \[([^\]]*)\]/m.exec(text)[1].split(',').filter((s) => s.trim()).length;
  };
  // The std-only workspace: its members and nothing else.
  assert.equal(count('native/nodeps/Cargo.lock'), members('native/nodeps/Cargo.toml'));
  // The outer one: its members, the root package, and the std-only crates it
  // builds on.
  assert.equal(count('native/Cargo.lock'), members('native/Cargo.toml') + 1 + members('native/nodeps/Cargo.toml'));
});

test('the version being built has release notes', () => {
  // The release is published by CI from this file. Without it there is no
  // release, so it is asked for here, where it costs a sentence to fix.
  const notes = path.join('docs', 'releases', `${current}.md`);
  assert.ok(fs.existsSync(notes), `${notes} does not exist: a release of ${current} needs its notes`);
  const text = fs.readFileSync(notes, 'utf8');
  assert.ok(text.trim().length > 200, `${notes} is too short to be release notes`);
  assert.ok(!/^# /m.test(text.split('\n')[0]), `${notes}: no title line; the release's title is "Sift ${current}" and the notes go under it`);
});

function copyOfTheFiles() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-version-'));
  for (const place of PLACES) {
    fs.mkdirSync(path.dirname(path.join(dir, place.file)), { recursive: true });
    fs.copyFileSync(place.file, path.join(dir, place.file));
  }
  return dir;
}

test('setting a version writes it to every place and to nothing else', () => {
  const dir = copyOfTheFiles();
  try {
    const before = Object.fromEntries(PLACES.map((p) => [p.file, fs.readFileSync(path.join(dir, p.file), 'utf8')]));
    const changed = setVersion('7.8.9', dir);
    assert.deepEqual(changed.sort(), PLACES.map((p) => p.file).sort());
    for (const place of readVersions(dir)) {
      assert.ok(place.versions.every((v) => v === '7.8.9'), `${place.file}: ${place.versions}`);
    }
    // Nothing but the version moved: put the old one back and every file is
    // byte for byte what it was. In particular no dependency's version, and no
    // third-party package in the lockfile, was touched on the way.
    for (const place of PLACES) {
      const after = fs.readFileSync(path.join(dir, place.file), 'utf8');
      assert.notEqual(after, before[place.file]);
      const lines = (text) => text.split('\n');
      const moved = lines(after).filter((line, i) => line !== lines(before[place.file])[i]);
      assert.ok(moved.length > 0 && moved.every((line) => line.includes('7.8.9')), `${place.file}: ${moved.join(' | ')}`);
    }
    setVersion(current, dir);
    for (const place of PLACES) {
      assert.equal(fs.readFileSync(path.join(dir, place.file), 'utf8'), before[place.file], place.file);
    }
    // Setting what is already there changes no file.
    assert.deepEqual(setVersion(current, dir), []);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('a version that is not three numbers is refused before any file is written', () => {
  const dir = copyOfTheFiles();
  try {
    for (const bad of ['1.2', '1.2.3.4', 'v1.2.3', '1.2.3-beta', '1.2.x', '', ' 1.2.3', '1.2.3\n']) {
      assert.throws(() => setVersion(bad, dir), /not a version of the form 1\.2\.3/, JSON.stringify(bad));
    }
    for (const place of readVersions(dir)) {
      assert.ok(place.versions.every((v) => v === current), place.file);
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
