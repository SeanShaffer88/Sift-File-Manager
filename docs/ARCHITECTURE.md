# Architecture

The design follows from one constraint: **nothing that touches disk or network
may run on the thread that serves the interface.** Everything else — the payload
format, the worker layout, the cache-vs-source-of-truth split — is downstream of
that.

## 1. Threads

```
node main thread ─── http server, route dispatch, operation engine bookkeeping
      │
      ├── scan pool (cores-1, max 6)  readdir, lazy stat, colour/tag resolution
      ├── search worker (1)           FTS5 query + vector scan, read-only handle
      └── index worker (1)            extraction, embedding, index writes
```

Why a single index worker rather than a pool: SQLite serialises writers anyway,
and a single writer keeps progress reporting coherent and makes "cancel the index
build" a well-defined operation. The search worker holds a `readOnly` handle so a
query can never block the indexer's writes.

Why the scan pool is a pool: folder listings are independent, short and
latency-sensitive. Six workers mean a slow network share being stat-ed does not
delay a request for a local folder.

Workers are **not** `unref`'d. A pool that keeps no handle keeps no promise — an
`await` on a job could deadlock because the event loop has nothing left to do
(this was a real bug caught by `test/pool.test.mjs`). Shutdown terminates workers
explicitly.

### What the request thread is allowed to do

Parse a URL, read a small JSON body, validate a path, call a worker or the
operation engine, serialise a result. That is all. If you find yourself adding a
`fs` call to a route handler, it belongs in a worker.

The one exception is `GET /api/file`, which reads a preview from disk on demand.
It is bounded to 4 MB and it is a single read on a user action, not a directory
walk. It is a candidate for moving into the scan pool.

## 2. Listing payloads

Two decisions account for the 100k-folder number.

### No stat per entry

`readdir(withFileTypes)` returns each entry's type from the directory data we just
read. A `stat` per entry is a separate syscall: ~9 µs each, so 100,000 of them is
~934 ms. That single line is the "folder takes a second to open" complaint.

- Folders up to `EAGER_META_LIMIT` (4,000 entries) get eager sizes and mtimes,
  fetched through a 48-way concurrent stat loop. Directories are stat-ed too —
  their mtime is what people sort by — but their size is recorded as -1.
- Larger folders skip it. Metadata for rows that scroll into view is requested in
  batches via `POST /api/stat/many` (max 400 paths) after each paint, and patched
  into the live listing in place: `Listing.fillStats()` writes into the typed
  arrays and invalidates only the affected cached rows, so the fill costs no
  re-sort, no re-decode and no layout change.
- Unfilled rows read `NaN` internally and render as `—`. `0 B` would be a claim,
  and a false one; the notification arrives a frame later, the lie does not.

The batch is deliberately viewport-sized (plus 24 rows of overscan above and 48
below) rather than folder-sized, because the point of skipping the stat is that
the cost scales with what the user looks at, not with what exists.

### Columnar transport

```jsonc
{
  "encoding": "columnar-v1",
  "n": 100000,
  "names": "doc-000000-report.md\ndoc-000001-scan.csv\n…",  // one newline-joined blob
  "columns": {
    "kind":    "base64 Uint8Array",   // 100 KB
    "size":    "base64 Float64Array", // 800 KB
    "mtime":   "base64 Float64Array", // 800 KB
    "symlink": "base64 Uint8Array"
  },
  "stats_included": false
}
```

Total ~2.2 MB versus ~17 MB for the equivalent array of objects, and the client
decodes straight into typed arrays instead of walking 100,000 objects.

On the client, `Listing.get(i)` materialises a row object on demand into a bounded
cache (4,096 entries). A virtualised list touches ~40 rows, so a 100k listing
allocates ~40 objects.

## 3. Rendering

- **Virtualised list.** Only rows in the viewport plus overscan exist in the DOM.
  Rows are recycled from a pool and patched in place; there is no reconciliation
  pass.
- **Incremental painting.** Scrolling repaints only rows that entered the window.
  Painting is budgeted at ~5 ms per frame; if the budget is exhausted, the rest is
  deferred to the next animation frame so the scrollbar never queues behind DOM
  work.
- **Sorting without allocation.** Sort a `Uint32Array` of indices, comparing
  against the typed arrays directly. A single cached `Intl.Collator` — a per-call
  `localeCompare` with options costs 493 ms for 100k names versus 26 ms.
- **Responsive columns.** The column set is chosen from the pane's measured width,
  so dual pane never renders a squashed header. The tag column only appears where
  there are tags to show.
- **One owner for the grid.** `Shell.applyLayoutClasses()` is the only place that
  writes `grid-template-columns`. Three places disagreeing about the layout is a
  bug class, not a feature.

## 4. Metadata: durable vs cache

| Data | Lives in | Survives |
|---|---|---|
| Tag assignments | file metadata stream **and** SQLite | rename/move (stream), query (SQLite) |
| Tag definitions (tree, colour) | SQLite | — |
| Folder colours (path → colour) | SQLite | — |
| Settings, operations, undo ledger | SQLite | — |
| Keyword index (FTS5) | SQLite | rebuildable |
| Vectors | SQLite | rebuildable |

The rule: **user-authored metadata is durable; indexes are caches.** Tag
assignments are the important case, so they are written to the file itself
(NTFS ADS on Windows, `user.sift.tags` xattr on POSIX) and projected into SQLite
for querying. If the portable write fails, the assignment is still recorded and
the response says which layer holds it — the UI shows a warning instead of
claiming portability it does not have.

**How the two copies are kept true to each other** (`lib/tagsync.mjs`, since
1.7.0; before it the copy in the file was written and never read, and nothing
told the database when a path changed):

- *What Sift moves.* The engine has one place where a path is renamed on the
  way to somewhere else, and after it the rows keyed by that path are re-keyed
  in one savepoint: `tag_assign`, `folder_color`, `excluded`, for the path and
  for everything under it. "Under" is a half-open range on the key
  (`>= path + sep` and `< path + the character after sep`), not `LIKE`: a path
  can hold `%` and `_`, and a range uses the primary key's index. A copy
  inserts the same rows under the new key. A removal deletes them.
- *What the files say.* One pass over the root reads every stream: a single
  `python3` process on POSIX, since Node cannot read an extended attribute and
  one process a file would be a hundred thousand of them; Node itself on
  Windows, where a stream is a file name. A path that carries tags and has no
  row gets rows. A path that has rows, is meant to carry a copy and has none
  is written again.
- *What it refuses to decide.* A row whose file is gone is kept, because a
  deleted file and an unmounted drive look alike. Where both sides speak and
  differ, neither is changed, unless Sift's own last write to that file
  failed, which says which side is stale. A deleted tag, and a file whose
  last tag was taken off while it could not be written to, are remembered in
  the settings table, so that a stale copy is not read back as news.

The weak point is identity. A row knows a file by its path and a pass knows
it by what it carries; nothing knows it by what it is. So a record left behind
by a file another program moved attaches to the next file made at that path.
Closing that needs the file's identity in the row, which is a change of
schema. Everything in the table whose third column is a dash is in SQLite and
nowhere else.

Colour resolution walks up the path with a prepared statement and a depth guard.
A single resolver serves the list, tree, breadcrumb and tab, which is what makes
inheritance consistent rather than approximately consistent.

## 5. Operations and the undo ledger

```
op            one row per user action: kind, source, dest, status, bytes, items
undo_step     N rows per op: kind, payload, guard, status, blocked_reason
```

Every reversible step stores a **guard**: the fingerprint of what it expects to
find before it may be reversed.

```jsonc
{ "path": "/…/acme-migration", "expect": { "exists": true, "mtime": 1796…, "size": 4096, "dir": true }, "requireEmpty": true }
```

Undo:

1. Fetch pending steps in reverse order.
2. Evaluate every guard. A failing guard marks the step `blocked` **with a reason**
   and skips it.
3. Apply the rest.
4. Report `fully_undone: false` and `partial: true` if anything was blocked. The
   operation's status becomes `partially_undone`.

Consequences:

- Reversing a folder creation refuses when the folder is no longer empty or its
  mtime moved. This is the Explorer data-loss bug from the incident report, as a
  test case.
- Reversing a copy removes only the copy, after checking it is still the file we
  wrote.
- Reversing a move checks the destination still holds the file we moved.

Deletes go to `<data>/trash/<batch>/` with a `manifest.json` holding each item's
original path, size, file count and fingerprint. Restore is a rename, so it is
instant and independent of the OS trash.

Cancellation is cooperative: the copy loop checks between 1 MB chunks. `cancel`
therefore cancels rather than "cancels after this file".

## 6. Keeping the index fresh

Two mechanisms, both off the request thread:

1. **Incremental diff** (always on, every 5 s, tightened to 1.2 s after a change).
   The indexer walks the tree and compares `(mtime, size)` against `file_index`,
   re-indexing only what changed and dropping rows whose file is gone. Measured at
   40–80 ms for this tree.
2. **Single-folder watch** (best effort). One non-recursive watcher moved as you
   navigate, so the folder you are looking at updates in ~1 s instead of on the
   next tick. Failures are reported, not fatal.

**A recursive watch of the whole workspace is deliberately not used.** On Linux
that allocates one inotify watch per directory; on a 100k-file tree it exhausts
`max_user_watches`, and Node re-emits `ENOSPC` as an unhandled `'error'` event
that killed the process. A file manager must not take itself down because a
folder was big. Windows builds should use `ReadDirectoryChangesW` on a single root
handle, which has no per-directory cost.

## 7. Failure isolation

- A malformed PDF is a per-file `status` in `file_index`, never an exception that
  reaches the request thread.
- Worker errors fail only the jobs that worker held; it is replaced and the pool
  keeps serving.
- The watcher's failures downgrade capability and tell the UI.
- Every route that streams a body returns the `STREAMED` sentinel so the JSON
  envelope is never written on top of an already-sent response (this crashed the
  server once; see `server/index.mjs`).

## 8. The rustyfiles adoption (1.5.0)

Eight features taken from a faster rival, each landed the way everything
here lands: an operation in `server/lib` first, then a route, then a
control. None of them added a dependency.

- **Archives** (`archive.mjs`) parse ZIP and tar in a worker; extraction
  and ZIP creation are operation kinds (`extract`, `archive-create`), so
  they inherit the queue, cancellation and the undo ledger.
- **DirectLook** (`preview.mjs`) is a classification plus one stat. The
  overlay's bytes travel over the routes that already exist, plus
  `/api/media`, which serves playable media with Range support.
- **The name index** (`nameindex.mjs`) is a rebuildable cache like the
  content index: a deduplicated name dictionary, entries referencing it,
  rebuilt in a worker and updated incrementally from the watcher's change
  path. `usn.mjs` parses NTFS journal records as a pure function; no code
  path reads a live journal, because Node's built-ins expose no way to.
- **Copy options** ride the operation's existing `options` field: parallel
  small-file copying, byte-verify, and a speed cap checked between chunks.
- **Sessions, Git status, folder sizes, disk usage** (`browse.mjs`) are
  settings rows, one cached child process, and a cached walk. Nothing
  user-authored lives only in the size cache.
- **Bulk rename and rules** (`bulkrename.mjs`, `rules.mjs`) plan purely
  and execute through `engine.submit`, so every step is a ledger entry.
  Redo is an engine method with precondition guards, symmetric to undo.
- **Frecency and address commands** (`frecency.mjs`, `launch.mjs`): picks
  are a table; the address plan resolves a place before a program, and a
  program is spawned from a known list with an argument array, never a
  shell string.
- **Native drag and drop** is in the reducer, `state.rs`, in the std-only
  core. 1.5.0 added a second state machine for it beside that one, `dnd.rs`,
  which nothing fed; 1.7.0 deleted it.

## 9. Where the next 10× is

1. **Native shell.** The engine is already a local HTTP service; a GPUI or
   Win32+Direct2D front end over the same API is the path to native input latency
   and system integration (context-menu shell extensions, drag to other apps,
   thumbnails, jump lists).
2. **ANN vectors.** Replace the exact scan with HNSW (`usearch`) behind the same
   `scanVectors` interface when the corpus passes ~10⁵ chunks.
3. **A real embedding model.** See [SEARCH.md](SEARCH.md).
4. **Directory metadata in bulk.** `getdents` already gives us type; sizes could
   come from a background indexing pass so even the first paint of a huge folder
   has its columns filled without a scroll-triggered fetch.
