# Contributing

Sift is one person's project so far. Reports are welcome, pull requests are
welcome, and of the two a report is often worth more: most of what is wrong
with it was found by somebody looking, not by a test.

- [The most useful thing](#the-most-useful-thing)
- [Reporting a bug](#reporting-a-bug)
- [Running the tests](#running-the-tests)
- [Reading what CI said](#reading-what-ci-said)
- [Rules, and habits](#rules-and-habits)
- [Where the tests are thin](#where-the-tests-are-thin)
- [Pull requests](#pull-requests)
- [Releases](#releases)

## The most useful thing

**Try the native shell on a Windows desktop and say what happened.**

It has been used by one person. Its drag and drop, released in 1.6.0, had
been used by nobody. Nothing in CI can open its window, so no test has ever
seen it on a screen. The first fault anyone found in it, a drive missing from
the address bar, was found from one screenshot.

Install the latest release, use it on files that do not matter, and fill in
the [native shell report](https://github.com/SeanShaffer88/Sift-File-Manager/issues/new?template=native-shell-report.yml).
"It all worked" is a report too, and nobody has sent that one yet either.

The same goes for the web app in a browser that is not Chromium, or on
Windows or macOS at all. The README's [known unknowns](README.md#known-unknowns)
is a list of things nobody has tried.

## Reporting a bug

Use the [bug report](https://github.com/SeanShaffer88/Sift-File-Manager/issues/new?template=bug-report.yml)
form. What helps, in the order it helps:

1. **Which Sift.** The version, and whether it is the web app or the native
   shell. The setup program's file name has the version; `npm start` prints it;
   `package.json` has it.
2. **What you did, what you expected, what happened.** Three sentences.
3. **A screenshot**, for anything on a screen. This matters most for the
   native shell, where pictures are the only evidence there has ever been.
   Crop out anything of yours you would rather not show: folder names are
   enough to see a layout fault.
4. **The system.** Windows version and display scale for the native shell.
   The browser and its version for the web app.
5. **For the web app, the end of `npm test`**: the lines that begin `# tests`,
   `# pass` and `# fail`, and any test that failed.
6. **For anything about speed, `npm run bench`**: its output, and what machine
   it ran on. A number without a machine is not a measurement.

**A security problem** should not go in a public issue. Write to the address in
`package.json`. What the server does and does not defend against is in
[Operating Sift](docs/OPERATING.md#local-api-security).

## Running the tests

The web app needs Node 22.5 or later and nothing else.

```
npm test                 # everything: about ten seconds
npm run test:coverage    # the same, with the table at the bottom of this page
npm run seed             # once: the 100,000-file folder the benchmarks open
npm run bench            # the three budgets that need no browser
npm run bench:check      # the tables in the documents, against the code and that run
node tools/bench-scale.mjs   # what a listing costs above 100,000 entries
```

Two tests are skipped unless `SIFT_BIN` names a built native binary; CI runs
them. One test starts the real server on port 5173, so it fails while a Sift
is running there.

The native shell is two Rust workspaces:

```
cd native/nodeps && cargo test    # the application itself: standard library only
cd native && cargo test --workspace   # the adapters, the window's entry point
```

About 450 tests on Linux and 500 on Windows. The ones that call Windows (the
shell, the clipboard, the Recycle Bin, the registry) run on Windows only, which
for most people means in CI.

## Reading what CI said

`.github/workflows/native.yml` has five jobs: `windows-latest`,
`ubuntu-latest`, `snapshot contract`, `engine`, and, for a tag, `release`.
`engine` is `npm test` on Linux, then the benchmark and the check of the
tables. A release needs all of them.

Every job that builds or tests also pushes its whole output to a branch,
because the place this project is written in cannot reach GitHub's log API:

```
git fetch origin ci-log-linux && git show FETCH_HEAD:ci-linux.log
```

The names are `ci-log-<job>` for a push, with `-pr` for a pull request, `-tag`
for a release and `-earlier` for a setup program made for an old release;
`<job>` is `windows`, `linux`, `engine` or `release`.

**They do not pile up.** Each name is a single commit with no parent, pushed by
force over the last run of its kind, so there are sixteen at most, each holding
one run. What a push replaces is left unreachable and GitHub collects it.
Nothing needs cleaning out. A name that is no longer written, after a job is
renamed, can be deleted with `git push origin --delete ci-log-<name>`.

They are branches and not tags or notes so that an ordinary `git fetch` of one
name gets one log. Do not base work on them.

## Rules, and habits

A rule here is something a check enforces. Everything else is a habit, and is
said to be one.

**Rules.** Each fails CI or `npm test`:

| Rule | Checked by |
|---|---|
| The web app has no dependencies: nothing declared, nothing imported but Node's own modules and files here | `test/no-deps.test.mjs` |
| The native application (`native/nodeps`) uses the standard library only | built offline with an empty cargo home; `.github/scripts/check-no-deps.ps1` |
| The rest of the native shell names three crates and no others: `eframe`, `egui`, `windows-sys` | `check-no-deps.ps1`. A fourth is a decision, written into that list |
| `unsafe` is allowed in one file, `native/platform/src/win32.rs` | `check-no-deps.ps1` |
| Rust compiles with no warnings, and clippy has none | CI, `-D warnings`. Clippy does not run anywhere else: expect to learn from CI |
| One version number, everywhere, with notes for it in `docs/releases/` | `test/version.test.mjs`; `node tools/set-version.mjs X.Y.Z` writes it |
| The licences of what the native shell is built from are listed, and current | `test/third-party-notices.test.mjs` |
| The benchmark numbers in the README are the ones in `docs/BENCHMARKS.md`, inside the budgets the benchmark enforces | `test/bench-docs.test.mjs` |
| A link from one document to a heading or a file goes somewhere | `test/docs.test.mjs` |
| The database's tables are the ones its schema number stands for | `test/schema.test.mjs`. Changing a table means raising the number and adding a migration |
| The server answers this machine and its own page only | `test/api-guard.test.mjs` |

**Habits.** Nothing enforces these. They are how the code and the documents
already are:

- **Write it here unless there is a reason not to.** The renderer is
  hand-written; so are the PDF and ZIP readers. The reason is in the README:
  it keeps the thing provably local. A change that needs a package needs that
  argument made first.
- **Nothing that touches a disk runs on the thread serving the page.** It is
  the architecture's one rule, and it is not checked by anything but reading.
- **A document says only what was tried, and says what was not.** "Not tried"
  and "not measured" are ordinary sentences here. A claim with nothing to run
  behind it is a bug in the document.
- **A fix comes with the test that would have caught it**, and the test is
  seen to fail without the fix before it is trusted.
  [FINDINGS.md](docs/FINDINGS.md) has what happens otherwise.
- **A comment says why**, and what was wrong before, where something was.
- **Format like the file you are in.** JavaScript is two spaces, single quotes
  and semicolons. Nothing lints it, and nothing runs `rustfmt`.

## Where the tests are thin

Lines of the engine that `npm test` runs, by `npm run test:coverage` at 1.7.0
(Node's own coverage; nothing is installed for it):

<!-- coverage:start -->
| File | Lines | Branches | Functions |
|---|---|---|---|
| `server/workers/search-worker.mjs` | 44% | 50% | 0% |
| `server/lib/util.mjs` | 53% | 71% | 24% |
| `server/workers/index-worker.mjs` | 61% | 50% | 67% |
| `public/js/decode.js` | 68% | 30% | 25% |
| `server/lib/indexer.mjs` | 70% | 62% | 67% |
| `tools/check-readme-bench.mjs` | 72% | 70% | 89% |
| `server/index.mjs` | 75% | 74% | 53% |
| `server/lib/chunk.mjs` | 76% | 84% | 77% |
| `server/lib/ads.mjs` | 78% | 80% | 73% |
| `server/lib/watch.mjs` | 84% | 68% | 70% |
| `tools/set-version.mjs` | 84% | 86% | 96% |
| `server/lib/extract.mjs` | 85% | 70% | 88% |
| `server/lib/usn.mjs` | 87% | 76% | 100% |
| `server/workers/pool.mjs` | 87% | 74% | 82% |
| `tools/third-party-notices.mjs` | 87% | 88% | 88% |
| `server/lib/archive.mjs` | 89% | 70% | 96% |
| `server/lib/search.mjs` | 89% | 83% | 87% |
| `server/lib/nameindex.mjs` | 90% | 67% | 91% |
| `server/lib/ops.mjs` | 91% | 72% | 82% |
| `server/lib/rules.mjs` | 91% | 62% | 93% |
| `server/lib/browse.mjs` | 93% | 75% | 94% |
| `tools/native-profile.mjs` | 93% | 88% | 97% |
| `server/lib/bulkrename.mjs` | 96% | 79% | 100% |
| `server/workers/scan-worker.mjs` | 96% | 75% | 88% |
| `server/lib/preview.mjs` | 97% | 88% | 67% |
| `server/lib/db.mjs` | 98% | 83% | 100% |
| `server/lib/tagsync.mjs` | 98% | 92% | 91% |
| `server/lib/launch.mjs` | 99% | 48% | 100% |
| `public/js/labels.js` | 100% | 93% | 100% |
| `server/lib/frecency.mjs` | 100% | 50% | 100% |
| `server/lib/guard.mjs` | 100% | 92% | 100% |
| `tools/bench-budgets.mjs` | 100% | 75% | 100% |
<!-- coverage:end -->

What the table cannot say:

- **The page is not in it.** `public/js` is the browser shell, and no test
  loads it but for the words in `labels.js` and the decoding of a listing in
  `decode.js`. It was checked by a script driving Chromium, once, at 1.0.0,
  and what 1.7.0 added to it has not been run in a browser at all.
- **A covered line is a line that ran**, not a line that was checked. The
  test of cancelling ran the copy loop in every run since 1.0.0 and could
  not fail.
- **The Windows half of the engine never ran**: tags in NTFS streams, in
  `ads.mjs`.

The table is sorted with the thinnest first, so it is also the list of good
places to add a test: the search worker, the helpers in `util.mjs`, the routes
in `server/index.mjs`, the indexer's incremental pass, the watcher.

## Pull requests

- Open it against `main`. Say what it changes and how you know it works:
  which test, or what you tried.
- Keep it to one thing. A fix and a refactor are two pull requests.
- If it changes what a document says, change the document in the same pull
  request. The documents are checked as closely as the code is.
- If it is large, or changes a rule in the table above, open an issue first.
- CI runs on a pull request from a branch of this repository. From a fork it
  runs without publishing its log.

## Releases

A release is made by pushing a tag `vX.Y.Z` on `main`. CI packs the setup
program, installs with it, and publishes the release with the notes in
`docs/releases/X.Y.Z.md`. Nothing is attached by hand, and only the owner
tags.

The setup program is not built here: it is
[CrimsonInstall](https://github.com/SeanShaffer88/CrimsonInstall), the release
pinned in `native/crimsoninstall.json`, with Sift packed into it as
`native/installer.toml` describes. To move to another release of it, change the
pin (version, address, size, SHA-256) and let CI install with the result. A
fault of the pinned release that CI has seen is listed in the same file; no
release is published while one that blocks it is listed, and CI fails when a
listed fault no longer happens, so the list is taken down by the same change
that fixes it.

`main` carries the number of what is on it. Between releases that is a number
with no release, and the roadmap's first table says so.
