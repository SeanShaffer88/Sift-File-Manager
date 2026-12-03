// Sift's version, in every place it is written down.
//
//   node tools/set-version.mjs 1.2.0     write it everywhere
//   node tools/set-version.mjs           print where it is written, and what each place says
//
// A release is one number: the tag, the installer's file name, what Windows
// lists under installed apps, what `sift --version` prints and what the browser
// shell shows are all the same version, or a person comparing any two of them
// is misled. It is written in six files, because two build systems and their
// lockfiles each want it and so does the description the setup program is
// packed from, so this is the one way to change it and test/version.test.mjs
// is what notices when one of the six was changed by hand.
//
// Node built-ins only, like everything else here.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
export const REPO = path.resolve(HERE, '..');

export const VERSION_SHAPE = /^\d+\.\d+\.\d+$/;

// A [[package]] block of a Cargo lockfile that is one of ours: named sift-*
// and with no `source`, which is how a package from this repository appears.
function ownPackages(lock) {
  return lock
    .split(/\n(?=\[\[package\]\]\n)/)
    .filter((block) => /^\[\[package\]\]\nname = "sift-[^"]+"\n/.test(block) && !/\nsource = /.test(block));
}

// Each place the version is written: how to read it, and how to write it.
// `read` returns every version found there, so that one stray package in a
// lockfile shows up instead of hiding behind the first match.
export const PLACES = [
  {
    file: 'package.json',
    what: 'the browser shell, and the number the server reports',
    read: (text) => [JSON.parse(text).version],
    write: (text, v) => text.replace(/^(\s*"version":\s*")[^"]*(")/m, `$1${v}$2`),
  },
  {
    file: 'native/Cargo.toml',
    what: 'sift.exe and the crates beside it',
    read: (text) => workspaceVersion(text),
    write: (text, v) => setWorkspaceVersion(text, v),
  },
  {
    file: 'native/nodeps/Cargo.toml',
    what: 'the std-only crates',
    read: (text) => workspaceVersion(text),
    write: (text, v) => setWorkspaceVersion(text, v),
  },
  {
    file: 'native/Cargo.lock',
    what: 'the outer lockfile: our own packages in it',
    read: (text) => ownPackages(text).map(lockVersion),
    write: (text, v) => setLockVersions(text, v),
  },
  {
    file: 'native/nodeps/Cargo.lock',
    what: 'the std-only lockfile',
    read: (text) => ownPackages(text).map(lockVersion),
    write: (text, v) => setLockVersions(text, v),
  },
  {
    // CrimsonInstall's own format: flat `key = "value"` lines. The build
    // passes the version to `pack` as well; this is what a `pack` by hand
    // would use, and what the file says to a person reading it.
    file: 'native/installer.toml',
    what: 'what the setup program is packed from',
    read: (text) => [...text.matchAll(/^version = "([^"]*)"$/gm)].map((m) => m[1]),
    write: (text, v) => text.replace(/^version = "[^"]*"$/m, `version = "${v}"`),
  },
];

// The `version` under [workspace.package], and nowhere else: a dependency's
// `version = "0.31"` a few lines further down is not Sift's.
function workspaceSection(text) {
  const m = /^\[workspace\.package\]\n([\s\S]*?)(?=^\[|(?![\s\S]))/m.exec(text);
  if (!m) throw new Error('no [workspace.package] section');
  return { start: m.index, end: m.index + m[0].length, body: m[0] };
}

function workspaceVersion(text) {
  const m = /^version = "([^"]*)"$/m.exec(workspaceSection(text).body);
  return m ? [m[1]] : [];
}

function setWorkspaceVersion(text, v) {
  const s = workspaceSection(text);
  const body = s.body.replace(/^version = "[^"]*"$/m, `version = "${v}"`);
  return text.slice(0, s.start) + body + text.slice(s.end);
}

function lockVersion(block) {
  const m = /^version = "([^"]*)"$/m.exec(block);
  return m ? m[1] : '';
}

function setLockVersions(text, v) {
  return text
    .split(/\n(?=\[\[package\]\]\n)/)
    .map((block) =>
      /^\[\[package\]\]\nname = "sift-[^"]+"\n/.test(block) && !/\nsource = /.test(block)
        ? block.replace(/^version = "[^"]*"$/m, `version = "${v}"`)
        : block
    )
    .join('\n');
}

// What each place says, under `root`.
export function readVersions(root = REPO) {
  return PLACES.map((place) => {
    const text = fs.readFileSync(path.join(root, place.file), 'utf8');
    return { file: place.file, what: place.what, versions: place.read(text) };
  });
}

// Write `version` to every place under `root`. Returns the files that changed.
export function setVersion(version, root = REPO) {
  if (!VERSION_SHAPE.test(version)) {
    throw new Error(`${JSON.stringify(version)} is not a version of the form 1.2.3`);
  }
  const changed = [];
  for (const place of PLACES) {
    const file = path.join(root, place.file);
    const before = fs.readFileSync(file, 'utf8');
    const after = place.write(before, version);
    // Read it back through the reader: a writer that matched nothing would
    // otherwise report success and leave the file as it was.
    const now = place.read(after);
    if (now.length === 0 || now.some((v) => v !== version)) {
      throw new Error(`${place.file}: could not set the version (it reads back as ${JSON.stringify(now)})`);
    }
    if (after !== before) {
      fs.writeFileSync(file, after);
      changed.push(place.file);
    }
  }
  return changed;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const arg = process.argv[2];
  try {
    if (arg) {
      const changed = setVersion(arg);
      console.log(changed.length ? `set ${arg} in:\n  ${changed.join('\n  ')}` : `already ${arg} everywhere`);
      console.log(`next: write docs/releases/${arg}.md, which a release needs, and run npm test`);
    } else {
      const all = new Set();
      for (const place of readVersions()) {
        const distinct = [...new Set(place.versions)];
        distinct.forEach((v) => all.add(v));
        console.log(`${(distinct.join(', ') || 'none').padEnd(10)} ${place.file}  (${place.what})`);
      }
      if (all.size !== 1) {
        console.error('these do not agree');
        process.exitCode = 1;
      }
    }
  } catch (e) {
    console.error(`set-version: ${e.message}`);
    process.exitCode = 1;
  }
}
