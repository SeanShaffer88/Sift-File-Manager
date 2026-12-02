# Sift

A file manager built around one promise: **it never freezes.** Then, on top of
that: hierarchical colour tags, folder-path colour inheritance, local-first
semantic search, and transactional undo you can inspect before you trust it.

```
npm start          # → http://localhost:5173  (seeds a demo workspace on first run)
npm test           # the engine: undo guards, extraction, retrieval, worker pool
npm run bench      # the three non-DOM budgets, headless; the other two are in-app
```

No dependencies. Node 22 built-ins only (`node:sqlite`, `worker_threads`,
`node:http`), a hand-written renderer, and SQLite in WAL mode.

On Windows there is also something to install: from 1.1.0 on, every
[release](https://github.com/SeanShaffer88/Sift-File-Manager/releases) carries
`Sift-Setup-<version>-x64.exe`. It installs the [native shell](#a-native-shell-and-how-it-can-be-verified),
which is a preview, and not the application described below, which runs from
source as above. The native shell browses and opens files and, since 1.3.0,
renames, copies, moves and deletes them: in 1.3.0 by key only, and since
1.4.0 from a right-click menu as well. Since 1.6.0 files can be dragged
inside the window and dropped into it from Explorer. Nothing can be dragged
out of it.

![Sift](docs/shots/01-home.png)

---

## Why this is not another mockup

The product brief is a set of claims: folders open in under 200 ms, the UI never
blocks on disk, tags survive a file move, undo refuses to eat your work. Claims
like that are cheap. So every one of them has something you can run:

| Claim | How you can check it |
|---|---|
| A 100,000-entry folder opens in < 200 ms | Benchmarks panel (`Ctrl`+`K` → *Run benchmarks*), or `npm run bench` |
| Nothing disk-bound runs on the UI thread | Every `readdir`, `stat`, extract and embed happens in `worker_threads` — `server/workers/` |
| Tags survive a move | Tag a file, `mv` it, `getfattr -d` it — the metadata is in the file |
| Undo refuses to destroy data | `test/ops.test.mjs` — a folder gains content, undo is blocked with a reason |
| Search is local-only | Zero outbound calls in the code; extraction and embedding are in-process |
| Frame cost stays under 8 ms p99 | Frame-work sampler in the status bar and the benchmarks panel |
| The five benchmarks are real, method included | [BENCHMARKS.md](docs/BENCHMARKS.md) states each method and what it cannot see |

Measured on this checkout (median of warm runs, 100,000-file folder):

| Operation | Measured | Budget |
|---|---|---|
| Open a 100,000-entry folder | **75–98 ms** | < 200 ms |
| New tab in an existing window | **0.1–0.2 ms** | < 150 ms |
| Build a context menu | **0.8–1.1 ms** | < 50 ms |
| Memory after listing 100,000 entries | **11–20 MB** V8 heap | < 80 MB |
| Frame work during background churn | **5.8–6.2 ms p99** | < 8 ms |

Ranges are five consecutive in-app runs, because a single number is a sales
figure and a range is a measurement. The memory band is wide on purpose — it is
V8 heap after a listing, so where GC happens to land between runs moves it, which
is exactly why the budget is 80 MB and not 20.

The numbers in that table came from bugs this project found by measuring rather
than assuming — see [What measuring actually caught](#what-measuring-actually-caught).
Method for every row, including what each measurement *cannot* see, is in
[BENCHMARKS.md](docs/BENCHMARKS.md).

---

## What is in the box

### Layout: list, column, and dual pane — all three, not one

`Ctrl`+`1` / `2` / `3`. They are modes of the same window, not separate apps, and
each tab remembers its own layout and history. Dual pane keeps two independent
locations with in-pane breadcrumbs and a swap button. Column view is real Miller
columns: click a folder and it appends a column, click an earlier one and the
columns to its right are cut and rebuilt.

![Column view: a column per level, with the preview as the trailing pane](docs/shots/04-columns.png)

![Dual pane with per-pane breadcrumbs](docs/shots/05-dual-pane.png)

### Tabs that behave like browser tabs

`Ctrl`+`T` opens, `Ctrl`+`W` closes **that tab**, middle-click closes, drag
reorders, pinning shrinks a tab to its dot, locking holds a tab at its root (it
warns once per session, then holds silently). Closing the window with several
tabs open asks first. Closing the last tab opens a fresh one rather than leaving
an empty window.

### The omnibar and the command palette

One input (`/` or `Ctrl`+`K`) accepts a path, a search query, or a command
without mode-switching: type `/Clients/Acme` to go there, "invoice from last
month" to search, "dual" to change layout. Results are grouped — path, command,
search — and a control-click opens in a new tab.

![Command palette: one box, search results with retriever attribution](docs/shots/14-palette.png)

The palette is the same retrieval engine as full search — note the fused timing
in the header and the per-row `keyword` / `semantic` attribution — because there
is one input and it should not be a worse search than the dedicated one.

### Colour-coded folders with path inheritance

A colour is bound to a **path**, and every descendant inherits it. The most
specific match wins. The colour appears in three places at once so it works as a
scanning affordance rather than decoration: the folder icon, a gradient wash on
the row, and the tab dot plus breadcrumb dot when you are inside it.

This is the request the community keeps making — *"set a colour for a specific
path, and any sub-folder navigation down and back up again retains that colour"* —
and it is implemented as one resolver (`folderColorFor`) that walks up the path,
used identically by the list, the tree, the breadcrumb and the tab.

### Hierarchical tags that live in the file

Tags are **nested and first-class**: `Project/Acme/Urgent` is one row with a
`parent_id`, not three labels joined by a string. Deleting a parent cascades;
filtering on a parent includes descendants.

Storage is deliberately hybrid, and honest about which half is guaranteed:

1. **The file itself.** On Windows the tag list is written to the NTFS alternate
   data stream `sift.tags`; on POSIX to the extended attribute `user.sift.tags`.
   This is the durable copy: it survives rename and move, including moves made by
   other applications.
2. **SQLite (WAL).** A fast projection for querying, populated from the
   assignments so listings can resolve tags without touching the file system.

When the portable copy cannot be written — an unsupported volume, a network
share — the UI says so explicitly rather than pretending. The settings pane
reports which layer is active.

```console
$ curl -s -XPOST localhost:5173/api/tags/assign -d '{"path":"/Clients/Acme/invoice-2026-11.md","tag_id":3}'
{"path":"/Clients/Acme/invoice-2026-11.md","portable":true,"portable_via":"xattr", ...}
$ getfattr -d workspace/Clients/Acme/invoice-2026-11.md
user.sift.tags="{\"v\":1,\"app\":\"sift\",\"tags\":[\"Project/Acme/Invoice\"]}"
```

### Semantic search, local or not at all

No network calls. Ever. Indexing and querying both happen in worker threads on
your machine.

**Pipeline.** Extract text (53 extensions) → chunk on heading boundaries → embed
into 384 dimensions → store vectors in SQLite next to an FTS5 keyword index →
query by fusing BM25 and cosine ranks with **Reciprocal Rank Fusion** → rerank the
top candidates → show the matching passage.

**Explainability is part of the UI, not a debug flag.** Every result states
whether it surfaced from the keyword retriever, the dense retriever or both, with
the fused score and the cosine similarity. Stopwords are excluded from both
scoring and highlighting, so "the paper about sparse attention" does not highlight
"ei**the**r".

**And it will tell you when it has nothing.** Cosine is normalised against the
best candidate *in the same query*, which on its own makes every query look
answered — the least-bad row becomes "strength 1.0" by definition. There is an
absolute floor (0.25) under that normalisation, measured from the actual score
distribution, and hits below it are labelled `semantic · weak match` in a dashed
badge. Before the floor, a query for `inexpensive explorer` returned an unrelated
source file at **0.78**; now that row scores 0.40 and says it is weak.
[SEARCH.md](docs/SEARCH.md) has the distribution table and the regression test.

![Search with per-result retriever attribution](docs/shots/03-search.png)

Two scopes, preserved as distinct behaviours: **filter this folder** (`Ctrl`+`F`,
restricted to the current subtree) and **all indexed files** (`Ctrl`+`Shift`+`F`).
Each folder's exclusion is a first-class record, and "clear index" exists because
a privacy-conscious user needs a delete button, not a promise.

Supported extraction, all in-process:

| Family | Extensions |
|---|---|
| Markup & notes | `.md .markdown .txt .rst .org .tex .log` |
| Structured data | `.csv .tsv .json .jsonl .ndjson` |
| Documents | `.pdf` (content-stream text operators), `.docx .xlsx .pptx .odt .epub` (zip + XML) |
| Web | `.html .htm .xhtml` |
| Notebooks | `.ipynb` |
| Code | `.js .mjs .cjs .ts .tsx .jsx .rs .go .py .rb .java .kt .c .h .cpp .hpp .cs .php .swift .lua .sh .zsh .sql .css .scss` |
| Config | `.toml .yaml .yml .ini .cfg .conf` |

There is no Tika sidecar and no ONNX runtime in this build — PDF and OOXML
parsing are written from scratch on `node:zlib`, and the embedding is a
deterministic 384-d feature-hashed encoder rather than MiniLM. That is a
deliberate trade: it keeps the whole thing dependency-free and provably
local. [SEARCH.md](docs/SEARCH.md) documents exactly where a real model drops in —
one function, one interface — and what changes when it does.

### Transactional undo that can refuse

This is the feature where a mistake costs someone their data, so it is built like
a transaction ledger:

- Every operation writes an `op` row and a stack of `undo_step` rows.
- Every step carries a **guard**: the fingerprint (mtime, size, emptiness) of the
  state it expects to find.
- Undo runs the guards first. A step whose guard fails is marked `blocked` with a
  human-readable reason and is left untouched. The operation becomes *partially
  undone* and says so — it never "succeeds" while quietly skipping steps.
- **Inspect guards** shows, per step, exactly what would be reversed and what
  would be refused, *before* anything is touched.

The bug the community reports about Explorer's undo — reversing a folder creation
without noticing the folder had since gained an hour of work — is a test case:

```console
$ # create a folder, put work in it, then try to undo the creation
{"applied":0,"blocked":1,"fully_undone":false,"partial":true,
 "note":"1 step(s) refused because the file system changed since the operation",
 "blocked":[{"kind":"rmdir","reason":"modified since the operation: acme-migration (mtime/size changed)"}]}
```

Deletes go to Sift's own recycle area with a manifest, so restore is instant and
never depends on the OS trash being enabled. Copies are undone by removing only
the new copy; the original is never touched. Drag-and-drop and every destructive
action pass through a confirmation sheet that states, in words, whether it is a
copy or a move and where it is going.

![Undo history with per-step guards](docs/shots/08-undo.png)

### The operation queue

Every mutation is a queued operation with per-item status, progress, pause/resume
and a cancel that actually cancels (the copy loop checks between chunks, so
cancel is immediate rather than "after this 4 GB file"). The queue is visible at
`Ctrl`+`J` and it never blocks navigation.

### Archives open like folders

ZIP and tar/tar.gz list their entries like a folder. `Space` previews the
list, Extract runs through the operation queue — cancellable and undoable —
and a selection can be packed into a new ZIP from the right-click menu.
7z, RAR and password-protected archives are not supported: reading them
needs a library, and this build ships none.

### DirectLook

`Space` on a file opens a full-screen preview: image, video, audio, text
and code, an archive's contents, or a details card for anything else. The
arrow keys walk the folder while it stays open. `Esc` closes it.

### A name index next to the content index

File names are stored once in a dictionary and searched fast from the
palette, beside the content search. The index is kept current by the same
watcher that keeps the content index current. A parser for the NTFS change
journal is included and tested; reading the live journal needs a system
call Node does not expose, so on Windows the watcher does the job instead.

### Sessions, grouping, Git, sizes

Sessions save a set of tabs under a name and open them again later.
`Ctrl`+`Shift`+`T` reopens a closed tab, and a tab dragged out of the
window opens in a new window. The list can be grouped by type, date or
size. Inside a Git repository, changed files carry their status. A
folder's size is calculated on demand and cached, and a disk-usage
treemap shows what takes the space.

### Bulk rename, redo, and organizing rules

Rename many files from one pattern (`{name}`, `{ext}`, `{n}`, case,
find/replace); a plan that would collide is refused before anything moves.
`Ctrl`+`Y` redoes an undone operation, with the same guard discipline as
undo. Organizing rules match files by name, extension, kind, size or age
and move, rename or recycle them — a run first shows every step, then goes
through the operation queue, so it can be undone. Rules never run by
themselves unless one is turned on.

### The palette remembers, and can start programs

What you picked before, for the same letters, is offered first. Type a
known program (`code`, `wt`, `cmd`, `powershell`) and, when no place
matches first, it starts in the open folder. This can be turned off in
Settings. Copies can also verify themselves byte by byte and run under a
speed cap, both set in Settings.

---

## Architecture

```
┌───────────────────────────────────────────────────────────────────┐
│ render thread (browser)                                           │
│   hand-written renderer · virtualised list · frame-work sampler   │
└───────────────▲───────────────────────────────────────────────────┘
                │ JSON (columnar for listings, objects elsewhere)
┌───────────────┴───────────────────────────────────────────────────┐
│ request thread (node:http)                                        │
│   routes only. No readdir, no stat, no extraction, no DB scan.    │
└───▲───────────────▲───────────────────▲───────────────▲───────────┘
    │               │                   │               │
┌───┴──────┐  ┌─────┴──────┐  ┌─────────┴──────┐  ┌─────┴─────────┐
│ scan     │  │ search     │  │ indexer        │  │ operation     │
│ pool     │  │ worker     │  │ worker         │  │ engine        │
│ readdir  │  │ FTS5 +     │  │ extract, embed │  │ queue, undo,  │
│ statMany │  │ vector scan│  │ write index    │  │ guards        │
└──────────┘  └────────────┘  └────────────────┘  └───────────────┘
                     │                │                  │
                  ┌──┴────────────────┴──────────────────┴───┐
                  │ SQLite (WAL): tags · colours · FTS5 ·   │
                  │ vectors · ops · undo ledger · settings   │
                  └──────────────────────────────────────────┘
```

**The one rule.** Nothing that touches disk or network runs on the thread serving
the UI. Directory enumeration, `stat`, extraction, embedding, vector scanning and
file operations all live behind a worker or an async queue. The request thread
parses a small request and forwards it.

**Two payload decisions that bought most of the speed.**

1. *No `stat` per entry.* `readdir` with `withFileTypes` already knows the entry
   type from the directory it just read. A `stat` per entry costs ~9 µs — 934 ms
   for a 100k folder, which is exactly the "folders take a second to open"
   complaint. For folders large enough that this would dominate, sizes and mtimes
   are fetched lazily for rows that scroll into view (`POST /api/stat/many`, one
   batch per viewport, patched into the existing listing); for everything under
   4,000 entries they are filled eagerly, in 48-way concurrent batches.
   Directories get a stat too — their modified time is what people sort and scan
   by — but only their size is skipped. A row whose stat has not come back yet
   reads `—`, never `0 B`: an unknown number is not a claim.
2. *Columnar transport.* Rows as objects cost ~17 MB of JSON for 100k entries.
   Parallel typed arrays plus one newline-joined name blob cost ~2.2 MB and decode
   in ~7 ms. On the client, row objects are materialised lazily, so a
   100k listing allocates ~40 objects, not 100,000.

**Rebuildable caches.** Tags and colours are user-authored and durable (in the
file plus SQLite). Keyword and vector indexes are caches: corrupt them and the
worst case is a background rebuild, not lost metadata.

**Cancellable I/O.** Folder listing streams, copies check a cancel flag between
chunks, and the indexer can pause or stop mid-corpus. A slow network share cannot
hold the window hostage.

---

## What measuring actually caught

Findings that only appeared because something was measured or read rather than
assumed. Each is in the code with a comment explaining it, and the retrieval one
has a test that fails without the fix.

1. **`localeCompare` with per-call options.** Sorting 100,000 names with
   `a.localeCompare(b, undefined, {numeric:true})` took **493 ms** — a frozen
   window on every folder open and every sort. A cached `Intl.Collator` does the
   same job in **26 ms** (19×). The p99 frame cost while that sort ran fell from
   **555 ms to 3 ms**; the steady-state p99 during scrolling is 5.8–6.2 ms, which
   is the number in the table above.
2. **Eagerly allocating 100,000 row objects** in the browser, when a virtualised
   list only ever needs ~40. Replaced with a bounded lazy cache.
3. **A recursive native file watcher that killed the whole server.** Pointing
   `fs.watch({recursive:true})` at a 100k-file tree exhausts the per-user inotify
   limit, and Node re-emits the resulting `ENOSPC` as an unhandled `'error'`
   event — the process died. Replaced with an incremental mtime/size diff
   (~40–80 ms per pass) plus a single non-recursive watch on the folder being
   browsed. Both paths verified: a file created in the browsed folder is
   searchable within ~1 s; a file created elsewhere is picked up by the next diff.
4. **`external-content` FTS5 needs its retraction form.** Deleting from the
   content table left stale tokens matchable, so a re-indexed document kept
   answering for its old text. Fixed with the `'delete'` command.

5. **Directories had no modified time.** The metadata pass assigned `size = -1` to a
   directory and skipped its `stat` entirely, so every folder in the list showed a
   blank Modified column. Caught by reading a real listing, not by a unit test;
   directories are now stat-ed for their mtime with size still skipped.
6. **The lazy-metadata path was never connected to the list.** The route existed,
   the worker job existed, and the README described the behaviour — but no client
   code ever called `POST /api/stat/many`, so a 100,000-file folder showed `—` for
   every size and date, forever. This is the most useful kind of finding: the
   documentation was a specification, and the code did not implement it. Fixed by
   requesting a viewport-sized batch on paint and patching the rows in place; at
   ~35 ms per batch it stays off the critical path.
7. **The worker pool `unref`'d its workers**, so an `await` with nothing else on
   the event loop deadlocked. A suite that should finish in 0.9 s hung for as long
   as you were willing to wait — which is what a test suite is for.

Three smaller ones: the PDF tokeniser shadowed its own stack variable and silently
dropped bracketed `TJ` arrays (looked fine on a single-page test PDF; the suite
caught it); `ftsQuery` skipped the stopword list its lexical twin used, so "the
paper about…" flooded on function words; and **the frame sampler reported LoAF
long frames as a p99** when it had fewer than eight paint samples, printing
`p99 61 ms` next to a documented 6 ms. It was measuring "the one 61 ms frame that
happened" and calling it a percentile. Under 20 samples the UI now reports the
worst paint and the sample count, and the benchmark row declines to issue a verdict
at all rather than issue a false one.

That last one names the pattern: **the numbers in this build that were wrong were
all wrong by substitution, not by arithmetic**. Cosine normalised against the
query's own best match. A percentile over four samples. A size column showing
`0 B` for a value that had not arrived yet. None of them crashed, all of them
looked like success, and each was found by asking "what is this number actually
computed from?" rather than by asserting it should be lower.

---

## A native shell, and how it can be verified

The architecture doc's last item — *"a GPUI or Win32+Direct2D front end over the
same API"* — exists as `native/`: a Windows file manager window in Rust. It reads
the real file system on worker threads, and lays the engine's tags and folder
colours over what it lists.

It is built as two halves. The application itself — state, commands, selection,
layout, the file-system workers — is a workspace that depends on nothing but the
Rust standard library and contains no `unsafe`. Around it sit three adapters:
one that draws the application's scene with egui, one that makes the Win32
calls, and one that opens the window. Because the inner half has no window and
no disk of its own, every key press, click and frame can be driven from a test.

The development sandbox has no official Rust toolchain, no crates.io and no
display, so "it builds" has to mean something checkable. `.github/workflows/native.yml`
is therefore part of the deliverable. On `windows-latest` and `ubuntu-latest` it
builds the inner workspace with an empty cargo home and no network (so it cannot
be using a third-party crate), lints and tests everything with warnings as
errors, runs the real binary against a real folder, follows a tag from the
engine's database to a row in the native listing, and checks that a frame costs
the same in a folder of a thousand files as in one of a hundred thousand. On
Windows it also reads the finished `.exe` to confirm the icon and manifest are in
it, and uploads it. Because GitHub's log API is unreachable from the sandbox,
each job pushes its output to a `ci-log-windows` / `ci-log-linux` ref, so the
compiler's own words can be read back over git.

**It installs, and a release is not made without its setup program.** The
setup program is written here too: one crate that decides what installing means
and cannot touch the machine, the Win32 crate that can, and one that joins them
and carries the files. It installs for the person running it, without
administrator rights, and removes what it installed. On every push the Windows
job builds it and then uses it on the runner: installs, compares every file and
registry value with what should be there, updates, is refused while the program
is open, removes, and repeats all of it through the dialogs, which a script
reads and answers. A release is published by that workflow, from a tag, as its
last job, after all of that has passed. Nothing is attached by hand, so there
is no step to forget. The setup program is not code-signed, so Windows may
warn before running it.

What that does **not** establish: that it is right when a person looks at it.
For two releases nobody had. Then its author installed it at a Windows desktop,
opened it and sent one screenshot, and the drive was missing from the address
bar: a rounding error in a place every test had passed over. The fix is in
1.3.0, and two more pictures, of 1.3.0, show the drive drawn; 1.1.0 and 1.2.0
have the fault. Five pictures and one sentence are all that anyone has
reported, and nothing here measures the GPU. The
layout is tested as geometry, not as pixels, and the 8 ms frame budget is
**not** claimed for the native shell. Its window needs a graphics driver that
offers Vulkan or OpenGL, which the CI runner's does not, so CI has never seen
the window open. File names outside Latin, Greek and Cyrillic are drawn as
empty boxes.

Since 1.3.0 it also changes files: rename, new folder, delete to the Recycle
Bin, copy and move. **One person has used them**, its author, who opened
1.3.0 expecting a right-click menu and drag and drop and found neither:
every file operation in it is behind a key. 1.4.0 has the menu. Two pictures
of it show the menu open on a row and drawn as it was meant to be, and he has
said since that its entries work, and that copy, paste and delete work.
1.6.0 has dragging, which nobody had done in a real window when it was
released, and the [roadmap](ROADMAP.md) begins with what dragging still
cannot do. What
stands behind them is tests on a Windows machine, against the real Recycle Bin
and the real clipboard, and one of those tests is the best argument here for
writing them. It was written to ask a question and not to assert an answer:
what does Windows do with a file too large for the Recycle Bin, when the
program has told it not to ask? It deletes the file for good, and says
beforehand that it is recycling it. Sift now measures first, and refuses what
does not fit.

[NATIVE.md](docs/NATIVE.md) has the rules it is built on, how each one is
checked, the measurements and their limits, and what was found along the way;
[native/README.md](native/README.md) has how to run it and the full list of
what is missing; [ROADMAP.md](ROADMAP.md) has what comes next, beginning with
what 1.3.0 has not had: a person using it.

## Honest limits

A build that claims everything works is not worth trusting, so:

- **The UI is a browser renderer, not GPUI or Win32.** The brief's strongest
  architectural claim is that a native toolkit is the only way to hit these frame
  budgets. That claim is compatible with what is here — the budgets *are* met, and
  the reason is thread isolation and virtualisation rather than the toolkit — but
  it is not the same thing, and a real Windows build should be a native shell over
  this engine. No Electron or web framework is used; the renderer is hand-written
  and the payload format is designed for it.
- **The embedding is not MiniLM.** It is a deterministic feature-hashed encoder
  with the same interface and vector dimension. It finds real paraphrases (it
  scores "the paper about sparse attention" onto the right preprint) but it will
  not match a sentence transformer on hard semantic queries.
  [SEARCH.md](docs/SEARCH.md) is explicit about the seam and the cost of
  crossing it.
- **The vector index is an exact scan, not HNSW/FAISS.** Correct and dependency-free
  at the corpus sizes here (a few thousand chunks); at 10⁶ chunks it needs an ANN
  structure, and the protocol for adding one is documented.
- **Tag portability is exercised via xattrs on Linux in this checkout.** The
  Windows ADS path is implemented but was not run on Windows here; the tests cover
  whichever layer the volume supports and assert honest reporting when neither
  works.
- **`npm test` covers the engine, not the DOM.** The UI was verified by driving a
  real Chromium against a running instance (screenshots in `docs/shots/`), but
  that harness is not committed as a test dependency.
- **Cancellation is cooperative.** A cancel lands between chunks (1 MB reads), not
  mid-syscall.
- **The embedding finds paraphrases, not synonyms.**A feature-hashed encoder
  matches lexical overlap with weights, so "cheap file manager" will not find a
  document that only ever says "inexpensive explorer" — it has no notion of
  synonymy, only of shared substrings. It reliably beats pure BM25 on word-order
  and partial-vocabulary queries, which is the gap it was written to close. A
  real model is a one-function swap ([SEARCH.md](docs/SEARCH.md)); until then, the
  honest description of the retrieval is *"BM25 plus a fuzzy lexical second
  opinion"*, and the per-result badges tell you which one fired on each hit.
- **Archives stop at ZIP and tar.** 7z, RAR and password-protected archives
  need a library this build does not ship, so they are listed as files, not
  folders.

- **The NTFS change journal is parsed, not read.** The parser is tested on
  synthetic records. Reading a live journal needs a system call Node's
  built-ins do not expose, so the name index is kept current by the diff
  watcher, like the content index.

- **The native shell has two drag-and-drop state machines, and uses one.**
  1.5.0 added one to the core (`native/nodeps/core/src/dnd.rs`): targets,
  effects, a drop plan, and tests, with nothing calling it. The dragging
  that 1.6.0 has in its window was written at the same time and apart from
  it, in `state.rs`, and does not use it. One of the two should go
  ([roadmap](ROADMAP.md)). The browser shell's own drag and drop is
  unchanged.

- **The 8 ms p99 budget is the one with the least headroom** — 5.8–6.2 ms, so
  ~1.3×, against 40× on the context menu. If this were shipped, that is the number
  to keep instrumented. It has already been broken once by a feature that looked
  free (lazy metadata filling, which cost 2× until it was debounced); see
  [BENCHMARKS.md](docs/BENCHMARKS.md).

---

## Layout of the repo

```
server/
  index.mjs              HTTP + API. Routing only.
  lib/
    db.mjs               schema, WAL, tag tree, colour resolution
    ops.mjs              operation queue, undo ledger, guards
    extract.mjs          53-extension extraction (PDF and OOXML from scratch)
    chunk.mjs            heading-aware chunking, 384-d embeddings
    search.mjs           hybrid retrieval: BM25 + vectors + RRF + rerank
    indexer.mjs          extraction/embedding orchestration, incremental sync
    watch.mjs            diff poller + browsing-folder watch

    archive.mjs          ZIP and tar as folders: list, read, extract, create

    nameindex.mjs        the name dictionary + entries, prefix-first search

    usn.mjs              NTFS change-journal record parser (pure, tested)

    preview.mjs          DirectLook classification: kind from a name + a stat

    browse.mjs           sessions, Git status, folder sizes, disk usage

    launch.mjs           address-bar plans: place first, known programs after

    frecency.mjs         palette picks, ranked by count discounted by age

    bulkrename.mjs       plan a multi-rename, execute it through the ledger

    rules.mjs            organizing rules: match, preview, apply via the queue
    ads.mjs              portable tag metadata (ADS / xattr / honest fallback)
  workers/
    pool.mjs             worker pool
    scan-worker.mjs      directory enumeration, metadata resolution
    search-worker.mjs    query execution against a read-only handle
    index-worker.mjs     index writer
public/
  index.html
  css/sift.css           design tokens, Mica materials, dark + light
  js/app.js              controller: commands, palette, sheets, benchmarks
  js/shell.js            tabs, layouts, tree, breadcrumbs, navigation
  js/vlist.js            virtualised list, incremental painting
  js/decode.js           columnar decoding, lazy rows, cached collation
  js/perf.js             frame-work instrumentation
  js/icons.js            inline SVG
test/                    the engine's tests, plus the native snapshot's (npm test)
tools/mkfixture.mjs      deterministic demo workspace + seeding
tools/bench-cli.mjs      the five benchmarks, headless
assets/                  app icon: source, PNG ladder, sift.ico (see assets/README.md)
tools/make-icons.sh      regenerates the whole icon set from the source artwork
tools/native-profile.mjs engine → tags-and-colours snapshot for the native shell
tools/set-version.mjs    the one version number: writes it everywhere, or checks it
tools/third-party-notices.mjs  the licences of what the native shell is built from

native/                  the native Windows shell, in Rust (see native/README.md)
  nodeps/                standard library only, no unsafe — its own workspace
    core/                the application: state, commands, layout, the driver
    fs/                  directory scanning on worker threads
    resgen/              .res writer for the icon, manifest and version
    install/             what installing, updating and removing mean
  platform/              Win32: shell verbs, clipboard, drives, registry, dialogs
                         (the only unsafe)
  render-egui/           draws the scene with egui; translates its input
  setup/                 the setup program: Sift-Setup-<version>-x64.exe
  bench/                 what a key press and a frame cost, headless
  notices/               licence texts for packages published without one
  src/main.rs            the window
  build.rs               writes the resource table the linker embeds
.github/workflows/       native.yml — the compiler of record for native/, and
                         what publishes a release
.github/scripts/         what its steps run: the boundary checks, building the
                         setup program, installing with it, publishing

docs/                    ARCHITECTURE.md · SEARCH.md · DESIGN.md · BENCHMARKS.md · NATIVE.md
docs/releases/           the notes of each release, and of the version on main;
                         CI publishes them with it
ROADMAP.md               what comes next, in order, and what the latest release has not had
```

## Keyboard

`Ctrl`+`T` new tab · `Ctrl`+`W` close tab · `Ctrl`+`Shift`+`T` reopen
closed tab · `Ctrl`+`1/2/3` layout ·
`Ctrl`+`K` palette · `Alt`+`Space` launcher · `Space` DirectLook ·
`/` omnibar (`:` for a path) · `Ctrl`+`F` filter folder ·
`Ctrl`+`Shift`+`F` search all · `Ctrl`+`Z` undo history · `Ctrl`+`Y` redo ·
`Ctrl`+`J` queue ·
`Ctrl`+`Shift`+`N` new folder · `F2` rename · `Del` delete ·
`Alt`+`←/→/↑` back/forward/up · `Ctrl`+`P` preview · `Ctrl`+`Shift`+`L` lock tab ·
`Ctrl`+`B` tree · `Ctrl`+`L` omnibar · `Ctrl`+`,` settings · `Ctrl`+`A/C/X/V`
select/copy/cut/paste · `Backspace` up · `?` the full list.

MIT licensed.
