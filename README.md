# Sift

A file manager built around one promise: **it never freezes.** Then, on top of
that: hierarchical colour tags, folder-path colour inheritance, local-first
search inside files, and transactional undo you can inspect before you trust it.

MIT licensed: [LICENSE](LICENSE). No dependencies: Node 22 built-ins only
(`node:sqlite`, `worker_threads`, `node:http`), a hand-written renderer, and
SQLite in WAL mode.

| If you are here to | Start at |
|---|---|
| **use it** | [Run it](#run-it) from source, or [install the Windows preview](#install-the-windows-preview). Then [Operating Sift](docs/OPERATING.md): where it keeps things, whom it answers, how to back it up. |
| **change it** | [CONTRIBUTING.md](CONTRIBUTING.md), then [Layout of the repo](#layout-of-the-repo). `npm test` runs everything there is. |
| **judge it** | [Why this is not another mockup](#why-this-is-not-another-mockup), [Honest limits](#honest-limits), and [what was found by checking](docs/FINDINGS.md). |

![Sift, the web app](docs/shots/01-home.png)

## Two programs under one name

There is a **web app**, which is what this README describes, and a **native
shell** for Windows, which is a preview and does much less. The setup program
on the releases page installs the native shell. It does not install the web
app, which runs from source.

| | Web app | Native shell |
|---|---|---|
| How you get it | `npm start`, and a browser | a setup program, on Windows |
| What it is | the application | **a preview** |
| Layout | list, columns and dual pane; tabs | one list, in one window |
| Search | inside files, by keyword and by fuzzy match; and by name | none: a filter on the folder on screen |
| Tags and colours | made, assigned, inherited; a file keeps its tags when it is moved, by Sift or by anything else | shown only, from a snapshot file; **none in the installed shell** |
| File operations | copy, move, rename, delete to Sift's own recycle area; a queue; undo that checks first | copy, move, rename, new folder, delete to the Windows Recycle Bin; no undo |
| Drag and drop | rows onto a folder or onto the tree; tabs | inside the window and in from Explorer, since 1.6.0; not out |
| Who has used it | a script, driving Chromium on Linux, at 1.0.0. Nobody has reported using it | **one person, its author.** Nobody had dragged anything in it when 1.6.0 was released |

The two share nothing while they run
([how they relate](docs/OPERATING.md#the-two-shells-do-not-share-anything-live)).

## Run it

```
git clone https://github.com/SeanShaffer88/Sift-File-Manager.git
cd Sift-File-Manager
npm start          # prints a link to open: http://localhost:5173/?token=…, on the demo workspace that comes with the repository
```

It needs Node 22.5 or later and nothing else: there is nothing to install.
Then, from the same folder:

```
npm test           # the engine: undo guards, extraction, retrieval, the API's rules, a cancel
npm run seed       # once: the 100,000-file folder the benchmarks open. Deletes nothing
npm run bench      # the three budgets that need no browser; the other two are in the app
npm run bench:check  # the numbers in this README, against the code and against that run
```

- **The demo is `workspace/` in the repository**, and Sift works in it: what
  you tag, move or delete there shows in `git status`. `git checkout -- workspace`
  puts it back. Point Sift at a folder of your own with `SIFT_ROOT`.
- **The port is 5173**, which is also Vite's. `PORT=5174 npm start` uses
  another.
- **It listens on this machine only**, and answers only whoever has its
  token: open the link `npm start` prints, which carries it once
  ([Local API security](#local-api-security)).

[Operating Sift](docs/OPERATING.md) has the rest: every setting, where the
database is, how to reset the demo.

## Install the Windows preview

Every [release](https://github.com/SeanShaffer88/Sift-File-Manager/releases)
from 1.1.0 on carries a setup program for the
[native shell](#a-native-shell-and-how-it-can-be-verified), which is a preview
and not the application described below. Up to 1.7.0 it is
`Sift-Setup-<version>-x64.exe`, a program built in this repository. From 1.8.0
it is `Sift-v<version>-x64-Setup.exe`, with `SHA256SUMS.txt` beside it:
[CrimsonInstall](https://github.com/SeanShaffer88/CrimsonInstall), an installer
by the same author, with Sift packed into it. From 1.9.0 a release carries a
second file, `SiftPortable_<version>.paf.exe` (the version as written, three
parts, as the PortableApps.com Installer names it): the same program as a
PortableApps.com Format portable installer — run it and Sift is put in the
folder you choose, with nothing written outside it and no administrator
rights asked for. The sums file covers both.

**Its uninstaller has a fault.** Removing Sift 1.11.0 deletes its files and
leaves *Sift* in Installed apps and in the Start menu. Running the setup
program once more, with `--uninstall`, removes those too
([what changed, and the fault](docs/NATIVE.md#the-setup-program)). The fault is
in CrimsonInstall 0.8.1, which 1.8.0 was packed with and 1.9.0, 1.10.0 and
1.11.0 are packed with too: the setup program is unchanged. What follows is what
it does, as CI found it on a Windows machine. Nobody had run
it by hand when 1.8.0 was released.

- **Windows may warn before running it.** The setup program is not code-signed,
  so SmartScreen can say *Windows protected your PC* and that it does not know
  the publisher: choose *More info*, then *Run anyway*. The one person who has
  installed an earlier release saw no warning, and why is not known.
- **Windows 10 or later, x64.** There is no ARM64 build. Windows 11 on ARM can
  run x64 programs, and nobody has tried this one there.
- **Where it goes.** By default into `%LOCALAPPDATA%\Programs\Sift`, for the
  person running it, without administrator rights: `sift.exe`, the licences,
  `install.json` and `Uninstall.exe`, with a folder in the Start menu and an
  entry in Installed apps. The window also offers an install for all users,
  another folder, and a shortcut on the desktop.
- **If an older Sift is installed, remove it first** (Settings, Apps, Installed
  apps). 1.1.0 to 1.7.0 were put into the same folder by a different program.
  The new one asks before writing over that, and then works; but the old Start
  menu shortcut is left behind, and so is a removal command that no longer
  works.
- **Close Sift before updating or removing it.** An update fails while Sift is
  open, and a removal leaves `sift.exe` behind without saying so.
- **Removing it.** Settings, Apps, Installed apps; or *Uninstall Sift* in the
  Start menu. It empties the folder Sift was installed into, so do not install
  into a folder that holds anything else. `Uninstall.exe` itself stays until
  Windows restarts, or until you delete it. Then, for the fault above:
  `Sift-v1.11.0-x64-Setup.exe --uninstall`.
- **What you get.** It browses and opens files and, since 1.3.0, renames,
  copies, moves and deletes them: in 1.3.0 by key only, and since 1.4.0 from a
  right-click menu as well. Since 1.6.0 files can be dragged inside the window
  and dropped into it from Explorer. Nothing can be dragged out of it. From
  1.8.0 the menu has *Open with…* and *Properties* as well, which open
  Windows' own windows. From 1.10.0 the folder on screen is read again by
  itself when another program changes it.

**Testers wanted.** 1.6.0's dragging was released without a person having
dragged anything. If you have a Windows desktop, install it, try it on files
that do not matter, and
[say what happened](https://github.com/SeanShaffer88/Sift-File-Manager/issues/new?template=native-shell-report.yml).
A screenshot is enough. One screenshot is how the first fault was found.

## Contents

- [Two programs under one name](#two-programs-under-one-name) · [Run it](#run-it) · [Install the Windows preview](#install-the-windows-preview)
- [Why this is not another mockup](#why-this-is-not-another-mockup): the claims, and the numbers
- [What is in the box](#what-is-in-the-box): layout, tabs, the palette, colours, [tags](#hierarchical-tags-that-live-in-the-file), [search](#search-inside-files-local-or-not-at-all), [undo](#transactional-undo-that-can-refuse), the queue, [drag and drop](#drag-and-drop), archives, previews, [the Text Lab](#the-text-lab), [a terminal](#a-terminal-that-is-not-an-interactive-one), [themes](#themes-as-variables), [the environment](#the-environment-with-its-secrets-masked)
- [Architecture](#architecture)
- [Local API security](#local-api-security)
- [Backup and recovery](#backup-and-recovery)
- [What measuring caught](#what-measuring-caught)
- [A native shell, and how it can be verified](#a-native-shell-and-how-it-can-be-verified)
- [Honest limits](#honest-limits), and the [known unknowns](#known-unknowns)
- [Accessibility](#accessibility)
- [Layout of the repo](#layout-of-the-repo)
- [Keyboard](#keyboard)
- [Contributing, and testers wanted](#contributing-and-testers-wanted)

Elsewhere: [Operating Sift](docs/OPERATING.md) ·
[Findings](docs/FINDINGS.md) · [Benchmarks](docs/BENCHMARKS.md) ·
[Search](docs/SEARCH.md) · [Architecture](docs/ARCHITECTURE.md) ·
[Design](docs/DESIGN.md) · [The native shell](docs/NATIVE.md), and
[running it](native/README.md) · [Roadmap](ROADMAP.md) ·
[what each picture shows](docs/shots/README.md)

---

## Why this is not another mockup

The product brief is a set of claims: folders open in under 200 ms, the UI never
blocks on disk, tags survive a file move, undo refuses to eat your work. Claims
like that are cheap. So every one of them has something you can run:

| Claim | How you can check it |
|---|---|
| A 100,000-entry folder opens in < 200 ms | Benchmarks panel (`Ctrl`+`K` → *Run benchmarks*), or `npm run bench` |
| Nothing disk-bound runs on the UI thread | Every `readdir`, `stat`, extract and embed happens in `worker_threads` — `server/workers/` |
| A tag is written into the file | Tag a file, `mv` it, `getfattr -d` it: the tag's path is still in it. Sift does not read it back yet, so [the list does not show it there](#honest-limits) |
| Undo refuses to destroy data | `test/ops.test.mjs` — a folder gains content, undo is blocked with a reason |
| Search is local-only | Zero outbound calls in the code; extraction and embedding are in-process |
| Nothing but its own page can use the API | `test/api-guard.test.mjs`: another site, another host name, a second instance |
| A cancel stops a copy at once | `test/cancel.test.mjs`: under 50 ms into a 512 MB file, and no part of it left behind |
| Frame cost stays under 8 ms p99 | Frame-work sampler in the status bar and the benchmarks panel |
| The five benchmarks are real, method included | [BENCHMARKS.md](docs/BENCHMARKS.md) states each method and what it cannot see |
| The numbers below are still the numbers | `npm run bench:check` reads this table back and holds it to the code and to a run |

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
than assuming: [FINDINGS.md](docs/FINDINGS.md). Method for every row, including
what each measurement *cannot* see, is in [BENCHMARKS.md](docs/BENCHMARKS.md).
They are for 100,000 entries; what happens above that is in
[Operating Sift](docs/OPERATING.md#above-100000-entries).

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
in the header and the per-row `keyword` / `fuzzy` attribution — because there
is one input and it should not be a worse search than the dedicated one. (The
picture is of 1.0.0, when the second word was still `semantic`.)

`Alt`+`Space` opens the same palette, empty. The keyboard list calls it the
launcher, because the palette can start programs. It is not a system-wide key:
it works while the page has the keyboard. On Windows `Alt`+`Space` is also the
key for a window's own menu, and which of the two wins there has not been
tried.

**The palette's first screen is the address-bar dropdown.** Before anything
is typed it shows the folders you have pinned, then the folders you have
visited most recently, each with when it was last visited ("3 h ago",
"12 Mar, 14:02"). Opening a folder is what records a visit; the ranking is
the same frecency the palette already used — visits discounted by age, so a
folder opened once today outranks one opened three times last month. Pin a
folder from the palette ("Pin / unpin current folder"), from the tree of
things below, or by right-clicking its breadcrumb. Pins live in the
database's settings, with everything else.

**Right-clicking a breadcrumb** opens a menu for that folder: open it, open
it in a new tab, pin or unpin it, its own history (how many times it has
been visited, and when last), and a cascading submenu of its child folders.
The children are read when the menu is asked for, not while the breadcrumbs
are drawn.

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

A tag is recorded in two places, and since 1.7.0 each is kept true to the
other:

1. **The file itself.** On Windows the tag list is written to the NTFS alternate
   data stream `sift.tags`; on POSIX to the extended attribute `user.sift.tags`.
   It travels with the file when anything renames or moves it on the same
   volume.
2. **SQLite (WAL).** What the list on screen reads, so that a listing resolves
   tags without touching the files. It finds a file's tags by its path.

**What Sift moves keeps its tags**: a rename, a move, a delete and its
restore, an undo, a redo. The database's record goes where the file goes, on
any volume, and a folder takes the tags of everything in it and its colour. A
copy has the tags of the original.

**What another program moves is found again.** Sift reads the copies back out
of the files when it starts, every two minutes, and a moment after the folder
on screen changes, and takes into the database what a file carries that the
database does not know. The same pass rebuilds a lost database from the
files: tag names, nesting, colours, and which file has which.

When the copy in the file cannot be written (a FAT volume, most network
shares) the UI says so rather than pretending, and for those files the
database is the only copy: their tags follow them only when Sift does the
moving.

Until 1.7.0 none of the three paragraphs above was true. The copy in the file
was written and never read, and the database was not told when a path
changed, so a tagged file that was renamed showed no tags, even when Sift
renamed it. What is still short, and it is not nothing, is in
[Operating Sift](docs/OPERATING.md#what-the-tag-lives-in-the-file-means-exactly):
the pass does not forget a file that has gone, it has not been run on Windows,
and on Linux it needs `python3`.

```console
$ curl -s -XPOST localhost:5173/api/tags/assign -H "X-Sift-Token: $(cat .siftdata/token)" -d '{"path":"/Clients/Acme/invoice-2026-11.md","tag_id":3}'
{"path":"/Clients/Acme/invoice-2026-11.md","portable":true,"portable_via":"xattr", ...}
$ getfattr -d workspace/Clients/Acme/invoice-2026-11.md
user.sift.tags="{\"v\":1,\"app\":\"sift\",\"tags\":[\"Project/Acme/Invoice\"]}"
```

### Search inside files, local or not at all

No network calls. Ever. Indexing and querying both happen in worker threads on
your machine.

**Pipeline.** Extract text (53 extensions) → chunk on heading boundaries → embed
into 384 dimensions → store vectors in SQLite next to an FTS5 keyword index →
query by fusing BM25 and cosine ranks with **Reciprocal Rank Fusion** → rerank the
top candidates → show the matching passage.

**Explainability is part of the UI, not a debug flag.** Every result states
whether it surfaced from the keyword retriever, the dense retriever or both, with
the fused score and the cosine similarity: its badge reads `keyword`, `fuzzy`,
or `keyword + fuzzy`. Stopwords are excluded from both
scoring and highlighting, so "the paper about sparse attention" does not highlight
"ei**the**r".

**And it will tell you when it has nothing.** Cosine is normalised against the
best candidate *in the same query*, which on its own makes every query look
answered — the least-bad row becomes "strength 1.0" by definition. There is an
absolute floor (0.25) under that normalisation, measured from the actual score
distribution, and hits below it are labelled `fuzzy · weak match` in a dashed
badge. Before the floor, a query for `inexpensive explorer` returned an unrelated
source file at **0.78**; now that row scores 0.40 and says it is weak.
[SEARCH.md](docs/SEARCH.md) has the distribution table and the regression test.

![Search with per-result retriever attribution](docs/shots/03-search.png)

**Why the badge says `fuzzy` and not `semantic`.** The second retriever is not
a sentence model. It is a vector of hashed pieces of words: it finds another
word order, or part of a word, and it does not know that *cheap* and
*inexpensive* mean the same. Until 1.7.0 the badge said `semantic`, the toggle
said *Semantic*, and the empty search page offered to "search by meaning",
while this README called it "a fuzzy lexical second opinion". The screen now
says what the README says, and pointing at a badge says what it means. The
picture above is of 1.0.0 and has the old word. The API still calls the
retriever `semantic` in its field names.

**One scope control, shared by both kinds of search.** The search view has
three scopes, and the name filter and the content search both take the same
one, so they can never disagree about what "here" means:

- **This folder** — the open folder only, not below it.
- **Subfolders** — the open folder and everything under it. This is what
  `Ctrl`+`F` has always done; it is the scope the view opens in.
- **Whole root** — everything Sift manages (`Ctrl`+`Shift`+`F` opens here).
  "Whole root" is the honest name for what a "system-wide" search can mean
  in Sift: the managed root and the indexes built over it. Folders outside
  the root are not searched, because they are not Sift's to search.

**Filtering by name** sits in the same view, under the same scope. Plain
substring matching is the default, as it has always been. The `.*` toggle
switches to a regular expression: a pattern that does not parse shows its
error and changes nothing — the list is never emptied by a half-typed
pattern — `Aa` makes matching case-sensitive, and *Insert pattern* offers
the common fragments (digits `\d+`, a file extension `\.ext$`, anchors,
a year) at the cursor. Name results come from the name index, so a scope
wider than the open folder can only find what the index has seen.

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

The recycle area is `.siftdata/.sift-trash/`, outside the folder Sift manages,
so it is not in any listing. It is the only way a delete goes: there is no
setting to use the system's trash instead. Nothing empties it but you:
*Empty the recycle area* in the palette says what it holds and deletes it for
good, all of it or what is older than 30 days.
[Operating Sift](docs/OPERATING.md#the-recycle-area) has its layout, and how
to get a file back out of it by hand if Sift will not start.

![Undo history with per-step guards](docs/shots/08-undo.png)

### The operation queue

Every mutation is a queued operation with per-item status, progress, pause/resume
and a cancel that actually cancels (the copy loop checks between chunks, so
cancel is immediate rather than "after this 4 GB file"). The queue is visible at
`Ctrl`+`J` and it never blocks navigation.

"Immediate" is held to a number: a cancel in the middle of a 512 MB file has to
end the operation within 50 ms and leave no part of the file behind
(`test/cancel.test.mjs`; it takes 2 to 5 ms here). Until 1.7.0 it did leave a
part, and called the operation failed: [FINDINGS.md](docs/FINDINGS.md).

### Drag and drop

Drag a row, or the whole selection by any row in it, onto a folder in the list
or in the tree at the side. That is a move, or a copy with `Alt` held, and a
sheet says which and where to before anything happens. Tabs are dragged to
reorder them, and out of the window to open a new one. Files cannot be dragged
in from the desktop or out to it: a drop carries Sift's own paths and nothing
else.

### Archives open like folders

ZIP and tar/tar.gz list their entries like a folder. `Space` previews the
list, Extract runs through the operation queue — cancellable and undoable —
and a selection can be packed into a new ZIP from the right-click menu.
7z, RAR and password-protected archives are not supported: reading them
needs a library, and this build ships none.

### DirectLook

`Space` on a file opens a full-screen preview: image, video, audio, text
and code, an archive's contents, or a details card for anything else. The
arrow keys walk the folder while it stays open. `Esc` closes it. Its text
is the previewer's first chunk; the pane below does the rest. On a text
file it also offers the Text Lab, with the text it has loaded as the input.

### The previewer

The preview pane is a small workbench, not just a picture of the file:

- **Text loads a chunk at a time.** The first 64 KB arrive at once and the
  pane says how much of the file is loaded; *Load more* appends the next
  chunk. A 40 MB log opens as fast as a note.
- **Find** searches the loaded text — match count, next/previous, and an
  honest "(loaded part)" when the file is not all here yet.
- **Highlight** colours code with a small hand-rolled tokenizer: keywords,
  strings, comments and numbers for JavaScript/TypeScript, Python, Rust,
  Go, CSS, shell and SQL, and JSON by shape. Anything else is shown plain,
  and the pane says so. Past 200,000 characters only the first part is
  coloured, and it says that too.
- **Edit** opens text in the pane and saves it back — atomically, a
  temporary file renamed over the original. Binary files, files over
  1 MB, read-only files, and files that changed on disk since they were
  opened are refused, in words, before anything is written.
- **Hex** shows any file's bytes — offset, hex, ASCII — one 8 KB page at
  a time, so a large file is never loaded whole to look at its head.
- **Compare…** sets the file beside another: a line-by-line diff for
  text, side by side for images, and for anything else an honest answer —
  sizes, and whether the bytes are the same when both are small enough
  to check. Same size alone is never called "the same."
- **Edit image** (PNG, JPEG, WebP, BMP) rotates, flips, resizes and crops
  on the page's own canvas — no codec is shipped for it. What it saves is
  always a **new file** beside the original, under a name you choose; a
  name that is taken is refused, so an edit can never overwrite the
  original or anything else. SVG is preview-only.

### The Text Lab

A slide-out panel of text transforms — 84 of them, in nine groups: split
and join, sort and order, pad, trim and align, slice, case, escapes and
encodings (URL, HTML, Morse, ROT13 and ROT47, code points), cleanup and
extraction, analysis (a diff, counts, word frequency, n-grams, entropy),
and novelty and generators. The panel is rendered from one registry in
the engine, and the tests run every entry in it, so a transform cannot be
listed and not work.

Transforms chain: build an ordered list of steps and they run in one pass,
each on the last one's output. The input is the previewed file's text, the
current selection, or text pasted in. The result can be copied, or saved
as a new file — the Lab never writes over the file its text came from, and
a name that is taken is refused. A step that fails stops the run and is
named: a pattern that does not parse says so, rather than returning
something quietly wrong. The pattern generator understands a small subset
of regex — literals, `\d \w \s`, classes with ranges, `(a|b)` choices, and
the counts `? * + {n} {n,m}` — and refuses the rest by name.

### A terminal that is not an interactive one

A panel at the bottom runs one command at a time in the folder Sift
manages and streams its output back, with a history and `Ctrl`+`C` to stop
the running command. It is **not an interactive terminal** — there is no
pseudo-terminal here, because that takes a native helper and this project
has no dependencies. A command is typed whole, run, and read back: a
program that prompts for input or draws a full screen (an editor, `top`)
will not work in it, and the panel says so where you will read it before
typing. The working folder starts at the root and `cd` is answered by
Sift, not a shell: a move out of the root, by spelling or by link, is
refused. Commands themselves are run by the machine's shell, as you, with
no list of allowed ones — that is what a terminal is, and it widens what
the API can do, which [Local API security](#local-api-security) now says.

### Themes, as variables

A theme is a set of values for 24 documented variables — the surfaces,
the text, the accent, the match colours — and nothing else. Dark and light
are built into the stylesheet; Midnight and Sepia are variable sets over
them, shipped to prove the mechanism, and a custom theme is a variable set
of your own, pasted into Settings. A paste is read before it is trusted:
a variable that is not on the list, or a value that is not a plain colour,
refuses the whole paste, the theme in use is kept, and what reaches the
page is rebuilt from the values — never the paste itself. One click in
Settings resets it all.

### The environment, with its secrets masked

A palette command lists the server process's own environment variables,
names and values, in a searchable table — except that a name holding a
key, a token, a secret or a password is listed by name only. Its value is
not sent to the page at all, so it cannot be read out of the page, the
network log, or a screenshot of either.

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

**Rebuildable caches, and what is not one.** Keyword and vector indexes are
caches: corrupt them and the worst case is a background rebuild. Tags and
colours are user-authored and are not: folder colours are in SQLite only. Tags
are in SQLite and in the files that have them, and can be read back from
there, where the volume holds the copy. They still need a backup, like
anything else you made ([Backup and recovery](#backup-and-recovery)).

**Cancellable I/O.** Folder listing streams, copies check a cancel flag between
chunks, and the indexer can pause or stop mid-corpus. A slow network share cannot
hold the window hostage.

---

## Local API security

The browser shell is a page talking to a local HTTP server, and whatever can
talk to that server can do what the page can: move and delete files inside the
root, and start one of seven named programs with arguments.

- **Bind address.** `127.0.0.1`, port 5173. Another machine cannot connect.
  `HOST` and `PORT` change them.
- **Host check.** A request must be addressed to `localhost`, `127.0.0.1` or
  `[::1]`, which stops a page on another site whose name has been pointed at
  this machine.
- **Origin check.** A request to `/api/` that a browser marks as coming from
  another site (`Sec-Fetch-Site`), or whose `Origin` is not this server, is
  refused. A request with neither header is a script, not a page, and is let
  in.
- **A token.** Every request to `/api/` must carry Sift's token, in the
  `X-Sift-Token` header or in the cookie that opening the printed link sets
  (HttpOnly, SameSite=Strict). The token is kept in the data folder, in
  `token`, readable by its owner; `SIFT_TOKEN` sets one instead. Without it
  the API answers 401, and the page says how to get in.
- **What a local process can do.** What it could do anyway: a program running
  as you can read the token file, as it can read your files. Another person
  logged in to the same machine cannot read it, and so cannot use the API.
- **The terminal widens it.** The terminal panel's endpoint runs commands
  through the same guard, and a command is not confined the way a file
  operation is: its working folder cannot leave the root, but the command
  itself is run by the shell as you, with no list of allowed ones. So a
  local process — or a page — that passes the guard can not only move
  files but run programs. That is the terminal being a terminal; it is
  stated here because it changes what "the API can do" means.

The rules are in [`server/lib/guard.mjs`](server/lib/guard.mjs) and each has a
test over a real socket (`test/api-guard.test.mjs`).

**Releases 1.0.0 to 1.6.0 have none of this.** They listen on every network
interface and answer anyone, so a web page, or another machine on the same
network, could use the whole API. That was found by reading the server in
order to write this section. [Operating Sift](docs/OPERATING.md#local-api-security)
has the detail, what is still open, and how to put it on a network on purpose.

## Backup and recovery

- **Where the database is.** `.siftdata/sift.db` in the repository, or wherever
  `SIFT_DATA` points. `npm start` prints it. The recycle area is beside it.
- **What is only there.** Folder colours, settings, sessions, organizing
  rules, the undo history, the notes on tags, and any tag that is on no file;
  and which file has which tag, for every file on a volume that would not
  take the copy in the file.
- **How to back it up.** Stop Sift and copy `.siftdata/`. Or, while it runs,
  ask SQLite for one consistent copy:
  `node -e "new (require('node:sqlite').DatabaseSync)('.siftdata/sift.db').exec(\"VACUUM INTO 'sift-backup.db'\")"`.
  Nothing in the app does this, and nothing reminds you.
- **If it is damaged.** Sift does not start, and says what SQLite said. It
  cannot repair a database. Restore a backup, or move the file away and start
  empty: the search index is rebuilt from the files, and everything in the
  line above is gone.
- **Does it rebuild tags from the files?** Yes, since 1.7.0, when it starts
  on an empty database: tag names, nesting, colours as each file last had
  them, and which file and folder has which. Tried on Linux, on ext4. Not
  tried on Windows.
- **Across versions.** The schema has a number, 3, which has not changed from
  1.0.0 to 1.7.0, so a database from any release opens under any other. From
  1.7.0 an older database is migrated in place, one version at a time, and a
  newer one is refused untouched. There is no migration downward: back up
  before an upgrade that changes the number.

[Operating Sift](docs/OPERATING.md#backup-and-recovery) has each of these in
full.

## What measuring caught

This was a section here, and is now [FINDINGS.md](docs/FINDINGS.md), because it
keeps growing. It is the best argument this project has for how it works.

Seven things found at 1.0.0 by measuring: a sort that froze the window for half
a second, a file watcher that killed the server, a feature the README described
that no code called. Eleven found at 1.7.0 by writing down how things work,
among them a server that answered anyone and a cancel that did not cancel.
And five more found by fixing those, among them a rename that moved the file
to the top folder, in every release, and said *Renamed*. One at 1.8.0, by a
test that failed once in ten runs: reading tags back from the files could
fail with *database is locked*.

**The numbers in this build that were wrong were all wrong by substitution, not
by arithmetic.** None of them crashed, all of them looked like success, and
each was found by asking what the number was actually computed from.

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
compiler's own words can be read back over git. Each of those refs is a single
commit that the next run of its kind overwrites, so they do not pile up
([CONTRIBUTING.md](CONTRIBUTING.md#reading-what-ci-said)).

**It installs, and a release is not made without its setup program.** Until
1.7.0 the setup program was written here. Since 1.8.0 it is
[CrimsonInstall](https://github.com/SeanShaffer88/CrimsonInstall) 0.8.1, by the
same author, with Sift packed into it: one release of it, pinned by its
SHA-256, and a file that says what Sift is
([Install the Windows preview](#install-the-windows-preview)). On every push
the Windows job packs it, reads back what went in, and then uses it on the
runner: installs, compares every file and registry value with what should be
there, updates, is refused a step back, repairs an install damaged on purpose,
removes, and does all of it again over a Sift that 1.7.0's setup program
installed. A release is published by that workflow, from a tag, as its last
job, after all of that has passed, and not while the setup program has a known
fault that blocks one. Nothing is attached by hand, so there is no step to
forget. The setup program is not code-signed, so Windows may warn before
running it. [NATIVE.md](docs/NATIVE.md#the-setup-program) has what the change
gave up, and what installing with it found.

What that does **not** establish: that it is right when a person looks at it.
For two releases nobody had. Then its author installed it at a Windows desktop,
opened it and sent one screenshot, and the drive was missing from the address
bar: a rounding error in a place every test had passed over. The fix is in
1.3.0, and two more pictures, of 1.3.0, show the drive drawn; 1.1.0 and 1.2.0
have the fault. Pictures are not tests, so the fix came with one: for every
drive letter, at every display scale Windows offers, the address bar is drawn
with the real fonts and the drive's name has to be in it, letter for letter,
inside its own region (`the_address_bar_names_every_drive_at_every_display_scale`
in `native/render-egui/tests/headless.rs`). Five pictures and one sentence are all that anyone has
reported, and nothing here measures the GPU. The
layout is tested as geometry, not as pixels, and the 8 ms frame budget is
**not** claimed for the native shell. Its window needs a graphics driver that
offers Vulkan or OpenGL, which the CI runner's does not, so CI has never seen
the window open.

**File names outside Latin, Greek and Cyrillic are drawn as empty boxes.** For
a file manager that is a hard limit. The text is drawn by the toolkit, egui,
from the fonts it carries, and those have these three scripts. (Windows' own
text renderer would fall back to other fonts by itself. Sift does not draw
through it, so that does not apply.) The way to fix it needs no new
dependency: read the fonts Windows already has for Chinese, Japanese and Korean
and hand them to the toolkit as fallbacks. It has waited because nobody can
look at the result: CI has never seen the window open, and the one person who
has is asked for one thing at a time. And it is only half a fix. The toolkit
does not shape text or lay it right to left, so Arabic, Hebrew and the Indic
scripts would get their letters and still be wrong.
[The roadmap](ROADMAP.md) has both halves.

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

It shares nothing live with the web app. Tags and colours reach it as a
snapshot file that `tools/native-profile.mjs` writes, the installed shell is
started without one, and so the Sift in the Start menu shows no tags at all
([how the two relate](docs/OPERATING.md#the-two-shells-do-not-share-anything-live)).

[NATIVE.md](docs/NATIVE.md) has the rules it is built on, how each one is
checked, the measurements and their limits, and what was found along the way;
[native/README.md](native/README.md) has how to run it and the full list of
what is missing; [ROADMAP.md](ROADMAP.md) has what comes next, beginning with
what the latest release has not had: a person dragging anything.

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
  that harness is not committed as a test dependency. How much of the engine
  the tests run is uneven: module by module, from 44% of the lines (the
  search worker) to 100%. Most of `server/lib` is above 85%; the routes in
  `server/index.mjs` are at 75% and the indexer at 70%. The table is in
  [CONTRIBUTING.md](CONTRIBUTING.md#where-the-tests-are-thin), and
  `npm run test:coverage` makes it again. Of the page's own code, in
  `public/js`, a test runs the words in `labels.js` and the decoding of a
  listing, and nothing else: what 1.7.0 added to the page has not been run
  in a browser.
- **Cancellation is cooperative.** A cancel lands between chunks (1 MB reads), not
  mid-syscall. With a speed cap set it can land up to 50 ms later. A cancelled
  folder keeps the whole files that had arrived, with a step in the undo
  history that takes them away again. A copy that fails is left the same way.
- **Tags follow a file, with limits.** A file another program moves shows no
  tags until the next pass, up to two minutes later. Its record at the old
  place stays until you tell Sift to forget it, and a new file made there
  first is taken for the old one. On a volume that will not hold the copy in
  the file, tags follow only what Sift moves. Reading the copies back needs
  `python3` on Linux and has not been run on Windows
  ([what the tag in the file means](docs/OPERATING.md#what-the-tag-lives-in-the-file-means-exactly)).
- **The API's token is a file.** It answers this machine only, and only
  whoever has the token; a program running as the person who started Sift
  can read that file ([Local API security](#local-api-security)).
- **A symbolic link is listed as a file with a `link` chip**, and is not
  opened as a folder. What is behind it is not indexed, and a path through it
  is refused if it leads outside the root. The check is made when the request
  arrives, so a link put in place a moment later is not caught
  ([symbolic links](docs/OPERATING.md#symbolic-links)).
- **Hidden means a name that begins with a dot.** Those are left out until
  `Ctrl`+`H`. Windows' hidden attribute is not read, so a file Explorer hides
  is listed here ([hidden files](docs/OPERATING.md#hidden-and-system-files)).
- **The index can miss a change, most of all on a network share.** It compares
  modified times and sizes every five seconds. A change that keeps both is not
  seen, and a share's client can report an old time for seconds to a minute.
  None of it has been run against a share
  ([network shares](docs/OPERATING.md#network-shares)).
- **The budgets are for 100,000 entries.** Above that the cost grows in
  proportion: opening a folder takes 178 ms at 250,000 before the page has
  done anything, and 398 ms at 500,000, where a sort holds the window for a
  fifth of a second. A million was not measured
  ([above 100,000](docs/OPERATING.md#above-100000-entries)).
- **Case and accents are handled by the keyword search and by nothing else.**
  It ignores case, and accents however they are written. The fuzzy retriever
  reads unaccented Latin letters and digits only, so text in any other script
  is not there for it. Tags are their names letter for letter: `Urgent` and
  `urgent` are two tags. And a name that macOS writes one way and a person
  types another is two names to Sift ([SEARCH.md](docs/SEARCH.md#case-accents-and-unicode)).
- **Windows paths longer than 260 characters** work in the native shell for
  listing, copying and renaming, and were not tried through the Recycle Bin,
  Open or the clipboard, which go through the Windows shell
  ([long paths](docs/OPERATING.md#long-paths-on-windows)).
- **The recycle area is emptied by hand.** There is a command for it. Nothing
  empties it on a timer or at a size, and a delete cannot be sent to the
  system's trash instead.
- **One Sift per data folder.** A second on the same port stops. A second on
  another port is not stopped, and the two do not know about each other
  ([running more than one](docs/OPERATING.md#running-more-than-one)).
- **x64 only.** The release has no ARM64 setup program.
- **The web app has been run on Linux.** Not on Windows, where tags go into
  NTFS streams, and not on macOS.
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

- **The 8 ms p99 budget is the one with the least headroom** — 5.8–6.2 ms, so
  ~1.3×, against 40× on the context menu. If this were shipped, that is the number
  to keep instrumented. It has already been broken once by a feature that looked
  free (lazy metadata filling, which cost 2× until it was debounced); see
  [BENCHMARKS.md](docs/BENCHMARKS.md).

### Known unknowns

The list above is what was measured or tried and found short. These were not
looked at, which is a different thing, and should not be read as fine:

- **What the GPU does.** Nothing here measures a frame on a real device. The
  8 ms budget is claimed for the web app's own work, in one browser, and not
  claimed for the native shell at all.
- **Whether a screen reader can use either shell.** Neither has been run with
  one. See [Accessibility](#accessibility).
- **Any language but English.** Every string on screen is written into the
  code in English. There is no way to translate one, and nobody has looked at
  how dates, numbers or right-to-left text come out.
- **Touch, and small screens.** Never tried. Dragging uses the browser's
  mouse drag, which most touch screens do not start.
- **Any browser but Chromium.** That is the one the pictures were taken in.
- **The web app on Windows or macOS**, as above; and with it, tags in NTFS
  streams, written or read back.
- **A folder of a million entries**, and what the list does when it is taller
  than a browser will make an element.
- **A network share**, for anything.
- **Long paths through the Windows shell**, and junctions.
- **Whether dragging works in a real window.** 1.6.0 was released without
  anyone having dragged anything in it.
- **Two Sifts on one database**, beyond what the database itself promises.

## Accessibility

Said plainly, because the rest of this README is thorough and this was not in
it: **neither shell has been used with a screen reader, and neither should be
assumed to work with one.**

The web app:

- **Keyboard.** The commands have keys, `?` lists them, and the palette
  reaches the rest by name. Whether every control can be reached without a
  mouse has not been checked one by one.
- **Focus.** There is a visible focus ring on whatever has the keyboard
  (`:focus-visible`, in the accent colour).
- **Roles and names.** The tab strip, the tree, the dialogs, the preview and
  the omnibar have roles or labels. **The file list does not**: it is a
  virtualised list of plain elements marked as presentation, so a screen
  reader is told nothing about rows, columns or what is selected. That is the
  centre of the application.
- **Motion.** Animations are cut to nothing under `prefers-reduced-motion`.
- **Contrast.** There is a dark and a light theme. Neither was checked against
  a contrast standard, and nothing answers to Windows' high-contrast mode
  (`forced-colors`) or to `prefers-contrast`.

The native shell is drawn, not built from controls. It gives Windows no
accessibility tree at all, so a screen reader sees a window with nothing in
it. It has one dark theme and no high-contrast mode.

The plan, in order: give the web app's list the roles of a grid, with the
selection and the position announced, and try it with a screen reader; check
both themes for contrast and add a `forced-colors` style; then the native
shell, which needs an accessibility tree written from its scene and is the
larger piece of work ([roadmap](ROADMAP.md)).

---

## Layout of the repo

```
server/
  index.mjs              HTTP + API. Routing only.
  lib/
    guard.mjs            whom the server answers: host names, origins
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

    previewops.mjs       the previewer's work: chunked text, hex pages, diffs,
                         highlighting, guarded saves, image save-as copies

    textlab.mjs          the Text Lab: 84 transforms in one registry, pipelines

    terminal.mjs         the terminal panel: one command at a time, in the root

    themes.mjs           themes as variable sets, read before they are trusted

    env.mjs              the environment, with a secret's value never sent

    browse.mjs           sessions, Git status, folder sizes, disk usage

    launch.mjs           address-bar plans: place first, known programs after

    frecency.mjs         palette picks, ranked by count discounted by age

    nav.mjs              visits, pins, the name filter, and the one scope

    bulkrename.mjs       plan a multi-rename, execute it through the ledger

    rules.mjs            organizing rules: match, preview, apply via the queue
    ads.mjs              the copy of a file's tags in the file (ADS / xattr)
    tagsync.mjs          tags follow their file: what Sift moves, and what it reads back
  workers/
    pool.mjs             worker pool
    scan-worker.mjs      directory enumeration, metadata resolution
    search-worker.mjs    query execution against a read-only handle
    index-worker.mjs     index writer
public/
  index.html
  css/sift.css           design tokens, Mica materials, dark + light
  js/app.js              controller: commands, palette, sheets, benchmarks
  js/labels.js           the words a search result uses for where it came from
  js/shell.js            tabs, layouts, tree, breadcrumbs, navigation
  js/vlist.js            virtualised list, incremental painting
  js/decode.js           columnar decoding, lazy rows, cached collation
  js/perf.js             frame-work instrumentation
  js/icons.js            inline SVG
test/                    the engine's tests, plus the native snapshot's (npm test)
tools/mkfixture.mjs      the demo workspace: npm run seed
tools/bench-cli.mjs      the benchmarks that need no browser: npm run bench
tools/bench-budgets.mjs  the five budgets, in one place
tools/check-readme-bench.mjs  the tables in the documents, against the code and a run
tools/bench-scale.mjs    what a listing costs above 100,000 entries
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
  platform/              Win32: shell verbs, clipboard, drives, registry, dialogs
                         (the only unsafe)
  render-egui/           draws the scene with egui; translates its input
  bench/                 what a key press and a frame cost, headless
  notices/               licence texts for packages published without one
  installer.toml         what Sift is, as CrimsonInstall reads it
  crimsoninstall.json    which CrimsonInstall the setup program is made from
  src/main.rs            the window
  build.rs               writes the resource table the linker embeds
.github/workflows/       native.yml — the compiler of record for native/, and
                         what publishes a release
.github/scripts/         what its steps run: the boundary checks, packing the
                         setup program, installing with it, publishing

docs/                    OPERATING.md · FINDINGS.md · ARCHITECTURE.md · SEARCH.md ·
                         DESIGN.md · BENCHMARKS.md · NATIVE.md
docs/shots/              pictures of the web app at 1.0.0 (README.md there says of what)
docs/releases/           the notes of each release, and of the version on main;
                         CI publishes them with it
ROADMAP.md               what comes next, in order, and what the latest release has not had
CONTRIBUTING.md          how to report, how to run the tests, the rules, where tests are thin
.github/ISSUE_TEMPLATE/  a bug report, and a report from someone who tried the native shell
```

## Keyboard

`Ctrl`+`T` new tab · `Ctrl`+`W` close tab · `Ctrl`+`Shift`+`T` reopen
closed tab · `Ctrl`+`1/2/3` layout ·
`Ctrl`+`K` palette · `Alt`+`Space` the palette again, empty · `Space` DirectLook ·
`/` omnibar (`:` for a path) · `Ctrl`+`F` filter folder ·
`Ctrl`+`Shift`+`F` search all · `Ctrl`+`Z` undo history · `Ctrl`+`Y` redo ·
`Ctrl`+`J` queue ·
`Ctrl`+`Shift`+`N` new folder · `F2` rename · `Del` delete ·
`Alt`+`←/→/↑` back/forward/up · `Ctrl`+`P` preview · `Ctrl`+`Shift`+`L` lock tab ·
`Ctrl`+`B` tree · `Ctrl`+`H` hidden files · `Ctrl`+`L` omnibar · `Ctrl`+`,` settings · `Ctrl`+`A/C/X/V`
select/copy/cut/paste · `Backspace` up · `?` the full list.

These are the web app's. The native shell has its own, in
[native/README.md](native/README.md).

## Contributing, and testers wanted

**The most useful thing anyone can do is try the native shell on Windows and
say what happened.** It has been used by one person. 1.6.0's drag and drop has
been used by nobody. A report with a screenshot, of something working or not,
is worth more than a patch:
[report on the native shell](https://github.com/SeanShaffer88/Sift-File-Manager/issues/new?template=native-shell-report.yml).

For anything else there is a
[bug report](https://github.com/SeanShaffer88/Sift-File-Manager/issues/new?template=bug-report.yml)
form, and [CONTRIBUTING.md](CONTRIBUTING.md): what evidence helps, how to run
the tests, which rules are enforced and which are habits, and where the tests
are thin. Pull requests are welcome. It is one person's project so far.

MIT licensed: [LICENSE](LICENSE).
