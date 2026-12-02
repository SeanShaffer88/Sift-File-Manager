# Operating Sift

Where it keeps things, whom it answers, how to back it up, and where it stops.

This is about the web app: the engine and the browser shell, which run from
source with `npm start`. The native Windows shell is a separate program with a
page of its own, [native/README.md](../native/README.md); where the two differ
on something below, this says so.

Everything here was read out of the code or tried, at 1.6.1, on Linux. Where
something was not tried, it says that instead.

- [Where things are](#where-things-are)
- [The demo workspace](#the-demo-workspace)
- [Local API security](#local-api-security)
- [Running more than one](#running-more-than-one)
- [Backup and recovery](#backup-and-recovery)
- [The schema, upgrades, and going back](#the-schema-upgrades-and-going-back)
- [The recycle area](#the-recycle-area)
- [Symbolic links](#symbolic-links)
- [Hidden and system files](#hidden-and-system-files)
- [Long paths on Windows](#long-paths-on-windows)
- [Network shares](#network-shares)
- [Above 100,000 entries](#above-100000-entries)
- [The two shells do not share anything live](#the-two-shells-do-not-share-anything-live)

## Where things are

| What | Where, unless told otherwise | Told by |
|---|---|---|
| The folder Sift manages, its *root* | `workspace/` in the repository | `SIFT_ROOT` |
| Its data folder | `.siftdata/` in the repository | `SIFT_DATA` |
| The database | `sift.db` in the data folder, with `sift.db-wal` and `sift.db-shm` beside it while it is open | |
| The recycle area | `.sift-trash/` in the data folder | |
| The latest benchmark run | `bench-latest.json` in the data folder | |
| The port | 5173 | `PORT` |
| The address it listens on | `127.0.0.1` | `HOST` |
| Other names it answers to | none | `SIFT_ALLOWED_HOSTS` |
| How often the index is compared with the disk | every 5000 ms | `SIFT_POLL_MS` |

`npm start` prints the root, the data folder and the database when it starts.
Git ignores `.siftdata/`.

If port 5173 is taken (it is also what Vite uses), `PORT=5174 npm start`.

To use Sift on a folder of your own:

```
SIFT_ROOT=/path/to/folder SIFT_DATA=/path/to/somewhere/else npm start
```

Keep the data folder outside the root. Inside it, the data folder is listed
like any other folder and can be deleted from the list.

## The demo workspace

`workspace/` comes with the repository: 66 files of a made-up small business,
tracked by git. It is the root unless `SIFT_ROOT` says otherwise, so **what you
tag, move or delete in the demo is a change to your checkout**, and
`git status` shows it.

- **`npm start` does not make anything on a fresh clone.** It seeds only when
  `workspace/Projects` is missing, which is after the demo has been deleted.
  The README used to say that a first run seeds a workspace.
- **`npm run seed`** adds what is missing and deletes nothing: any demo file
  that has gone, and `workspace/Archive/bulk-100k/`, the 100,000 files the
  benchmarks open. Git ignores that one folder. It takes ten seconds to two
  minutes, by the disk.
- **`npm run seed -- --reset`** deletes the whole of `workspace/` and builds
  the demo again. Until 1.6.1 that is what `npm run seed` did, without saying
  so: anything put in `workspace/` went with it.
- **To put the demo back as it came:** `git checkout -- workspace` restores the
  demo's own files, and `git clean -fd workspace` removes what was added. The
  100,000-file folder stays, because git ignores it; delete
  `workspace/Archive/bulk-100k` by hand.
- **To forget everything Sift knows:** stop it and delete `.siftdata/`. That is
  the tags, the colours, the settings, the index, the undo history and the
  recycle area.

With `SIFT_ROOT` set, nothing is ever seeded. Until 1.6.1 a first start with
`SIFT_ROOT` set spent two minutes writing the 100,000 files into the
repository's own `workspace/`, which nobody had asked for.

## Local API security

The browser shell is a page that talks to a local HTTP server. Anything that
can talk to that server can do what the page can do, so this is what it can do
and who is let in.

**What the API can do.** Everything the app can, inside the root: list folders
and read files, copy, move, rename, delete to the recycle area, extract
archives, run organizing rules, change settings. And one thing that is not
about files: `POST /api/address` starts a program. It starts one of seven by
name (`cmd`, `powershell`, `pwsh`, `wt`, `code`, `explorer`, a terminal), only
when the text names no place, with no shell in between, in a folder inside the
root. But it passes on the arguments it is given, and `powershell -Command …`
is a command. It can be turned off in Settings (*address commands*), and the
setting is itself an API call.

**There is no password and no token.** What keeps the API private is three
rules, in [`server/lib/guard.mjs`](../server/lib/guard.mjs), each with tests
over a real socket in `test/api-guard.test.mjs`:

1. **It listens on `127.0.0.1`.** Another machine cannot connect.
2. **A request must name this server in its `Host` header**: `localhost`,
   `127.0.0.1` or `[::1]`. This is for DNS rebinding, where a page on another
   site has its own name resolve to 127.0.0.1: its requests reach the socket,
   carry the other site's name, and are refused. It applies to the page as well
   as to the API.
3. **A request to `/api/` that comes from another site is refused.** A browser
   says where a request comes from, in `Sec-Fetch-Site` and in `Origin`.
   Anything but `same-origin` or `none`, and any `Origin` that is not this
   server, gets a 403 before the route is looked at. A request with neither
   header is not from a page, and is let through: `curl`, a script, a test.

Also: a file's own bytes (an image, a video) are sent with
`Content-Security-Policy: sandbox` and `X-Content-Type-Options: nosniff`, so
that an SVG with a script in it, opened as a page of its own, does not run as
Sift's page.

**Releases 1.0.0 to 1.6.0 have none of this.** They listen on every network
interface (`0.0.0.0`) and answer anyone. Any machine that can reach port 5173,
and any web page open in a browser on the same machine, can use the whole API,
the route that starts a program included. Do not run one of them on a network
you do not trust. This was found by reading the server to write this section.

**What is still open:**

- **Any program on this machine can use the API**, whoever it runs as. For a
  program running as you that adds nothing: it could delete your files itself.
  For another user of the same machine it adds a great deal: they can connect
  to `127.0.0.1:5173` and act on your files as you. A token, or a socket only
  you can open, would close this. Neither is built. Do not run Sift on a
  machine other people log in to.
- **A browser extension** allowed to run on every site runs inside Sift's page
  too, and is the page as far as the server can tell.
- **The root is enforced on the text of a path.** A symbolic link inside the
  root that points outside it is followed: see [Symbolic links](#symbolic-links).
- **A browser that sends neither header on a request from another site** would
  be let through. Every current browser sends `Origin` on such a request that
  changes anything; ones from before about 2020 do not all do so.
- **Plain HTTP.** On the loopback address that is the usual choice. On a
  network it is readable by anyone on the path.

**Putting it on a network.** `HOST=0.0.0.0` listens on every interface, and it
still answers only to this machine's own names until `SIFT_ALLOWED_HOSTS` adds
some: names separated by commas, where `.example.com` means any name ending so
and `*` means any name and any origin, which turns rules 2 and 3 off. There is
still no password. `npm start` says so when it starts this way.

## Running more than one

**A second `npm start` on the same port** stops at once and says the port is in
use. It has touched nothing by then: the port is taken first.

**Two on different ports with the same data folder** is not supported, and
nothing stops it. What is known about it:

- The database allows it. It is SQLite in WAL mode: any number of readers and
  one writer at a time. A writer that finds another writing waits up to eight
  seconds (`busy_timeout = 8000`), and then fails with `database is locked`,
  which reaches the page as a failed request.
- When the second one starts, it marks every operation the first has queued or
  running as *failed: interrupted by restart*. They go on running, and the
  history is put right as each one ends.
- Each has its own queue. Operations are one at a time within a Sift and not
  between two, so both can be moving the same files at once.
- Both compare the index with the disk and both write it.

A lock file in the data folder would turn this into a refusal. It is on the
[roadmap](../ROADMAP.md).

**Two with different data folders** on the same root share nothing but the
files, and the copy of each file's tags that is written into the file.

## Backup and recovery

Sift keeps two kinds of thing in its database: what you made, and what it can
make again.

| In the database | Also anywhere else? | If the database is lost |
|---|---|---|
| Tags: their names, nesting, colours, notes | no | **gone** |
| Which file has which tag | the tag's path is also written into the file, where the volume allows | **not shown again**, though the file still carries it: see below |
| Folder colours | no | **gone** |
| Settings, sessions, organizing rules, folders left out of the index | no | **gone** |
| The operation history and the undo ledger | no | **gone**, and with it undo, and restoring from the recycle area through the app |
| What the palette remembers | no | gone |
| The search index, the name index, folder sizes | made from the files | rebuilt: *Rebuild the search index* in the palette |

### What "the tag lives in the file" means, exactly

When a tag is put on a file, Sift also writes the file's list of tag paths into
the file: the NTFS stream `sift.tags` on Windows, the extended attribute
`user.sift.tags` elsewhere. It looks like this:

```
{"v":1,"app":"sift","at":1764633600000,"tags":["Project/Acme/Invoice"]}
```

That copy travels with the file when it is renamed or moved, by anything.

**Sift does not read it back.** The list on screen comes from the database,
which finds a file's tags by its path. So:

- **A file that is moved or renamed shows no tags at its new place, and that
  includes a file Sift moved.** The file keeps its copy; the database still
  has the tag under the old path, and nothing changes it. (Tried: tag a file,
  move it with Sift, list the folder it went to.) Moved back, it shows its
  tags again.
- After the database is lost, the files still carry their tag paths and Sift
  shows none of them. Only the preview pane reads the copy, one file at a
  time.
- The copy has the paths of the tags and nothing else: not their colours and
  not their notes.

To see the copy: `getfattr -n user.sift.tags FILE` on Linux,
`Get-Content FILE -Stream sift.tags` in PowerShell. Reading the copies back,
after a move and into a new database, is what the design promises and is not
written. It is the first thing on the engine's list in the
[roadmap](../ROADMAP.md).

**Where the copy could not be written, the database is the only copy.** That
is a network share, a FAT volume, any file system without streams or
attributes. The settings pane says which layer is in use, and
`SELECT path_key FROM tag_assign WHERE portable = 0` lists the files.

### Backing up

Everything is in the data folder. With Sift stopped, copy the folder.

With Sift running, the database is three files that have to agree, so do not
copy them one by one. SQLite will write one consistent copy:

```
node -e "new (require('node:sqlite').DatabaseSync)('.siftdata/sift.db').exec(\"VACUUM INTO 'sift-backup.db'\")"
```

or `sqlite3 .siftdata/sift.db ".backup sift-backup.db"` where the `sqlite3`
tool is installed. The recycle area is ordinary files in `.sift-trash/`; copy
it with them if you want deletes to stay restorable.

To restore: stop Sift, put `sift.db` back, delete any `sift.db-wal` and
`sift.db-shm` left beside it, start Sift.

There is no backup inside the app, and nothing reminds you.

### If the database is damaged

Sift does not check the database when it starts, and cannot repair one. A
damaged file is refused by SQLite with `database disk image is malformed`, or
`file is not a database`, and Sift does not start. (Tried, by overwriting part
of one.)

Then: restore a backup; or move `sift.db*` out of the way and start with an
empty database, which loses what the table above says is gone. The files in the
root are not touched by any of this.

`PRAGMA integrity_check` says whether a database is sound:

```
node -e "console.log(new (require('node:sqlite').DatabaseSync)('.siftdata/sift.db').prepare('PRAGMA integrity_check').all())"
```

## The schema, upgrades, and going back

The database's tables have a version number, kept in the database
(`meta.schema_version`) and in the code (`SCHEMA_VERSION` in
[`server/lib/db.mjs`](../server/lib/db.mjs)).

**It has been 3 in every release, 1.0.0 to 1.6.1.** No table has changed shape.
1.5.0 added tables (folder sizes, what the palette remembers, the name index,
organizing rules) that are made where they are first used and changed none
that existed.

So **a database from any release opens under any other**, upward or downward,
and nothing is migrated because nothing needs to be. A 1.1.0 database was
opened under 1.6.1 to check, and a test pins the tables to the number
(`test/schema.test.mjs`): changing a table without raising the number fails.

What happens when a table does change, from 1.6.1 on:

- **Upgrading.** The newer Sift finds the lower number and runs one step per
  version, each inside a transaction with its new number. A database is never
  left between two versions. Back it up first anyway: there is no step that
  goes down.
- **Going back.** An older Sift that finds a higher number refuses the
  database and leaves it untouched, saying which schema it has and which it
  knows. Use the newer Sift, restore the backup from before the upgrade, or
  point `SIFT_DATA` at an empty folder.
- **Releases up to 1.6.0 do not look.** They write their own number over
  whatever they find, and open it. That has been harmless only because the
  number has never differed.

## The recycle area

A delete in the web app moves the thing into Sift's own recycle area. It does
not use the system's trash, cannot be told to, and cannot delete outright.
(The native shell is the other way round: it uses the Windows Recycle Bin and
has no area of its own.)

- **Where:** `.sift-trash/` in the data folder, so outside the root unless you
  put the data folder inside it. It is not in listings, and the indexer skips
  it by name.
- **How:** each delete is a folder there, named for the time and the
  operation. Each thing deleted is in it as `0-name`, `1-name`, and so on,
  whole. Beside them is `manifest.json`:

  ```json
  {
    "id": "mioy3k2a-41",
    "created_at": 1764633600000,
    "items": [
      {
        "original": "/home/you/Sift-File-Manager/workspace/Clients/old.md",
        "kept": "/home/you/Sift-File-Manager/.siftdata/.sift-trash/mioy3k2a-41/0-old.md",
        "bytes": 1204,
        "files": 1,
        "expect": { "exists": true, "mtime": 1764630000000, "size": 1204, "dir": false, "ino": 2630417 }
      }
    ]
  }
  ```

- **Restoring:** undo the delete, from the undo history (`Ctrl`+`Z`). The undo
  checks first that what it kept is as it left it and that nothing has taken
  the old place.
- **Restoring when Sift will not start:** open the `manifest.json` of the
  delete and move each `kept` back to its `original`. They are ordinary files.
- **Nothing empties it.** There is no command to, and no limit of size or age.
  Deleting does not free disk space until the folders in `.sift-trash/` are
  removed by hand, and removing one makes that delete impossible to undo.
- **Between drives** a delete is a copy into the recycle area and then a
  removal of the original, so it takes as long as the copy.

## Symbolic links

In the web app:

- **A link is listed as a file, whatever it points at.** A link to a folder is
  not shown as a folder, cannot be opened as one from the list, and has no
  badge to say it is a link. (Whether each row is a link is worked out and
  sent to the page for folders of up to 4,000 entries. The page does not draw
  it.)
- **Nothing that walks the tree follows a link**: not the folder tree, the
  indexer, the name index or a folder's size. So a loop of links cannot trap
  them, and what is behind a link is not indexed or searched.
- **A copy copies the link**, not what it points at. A delete moves the link.
- **A path that goes through a link is followed.** Typing `/link/sub` lists
  what the link points at, wherever that is. The root is enforced on the text
  of a path and not on where it leads, so **a link inside the root that points
  outside it gives the app, and the API, the outside**: to list, to read, and
  to copy into. Sift does not make links, and its archive reader makes files
  and folders only. A link that is already in a folder you point it at is
  trusted.

In the native shell a link is shown as what it points at, so a linked folder
can be opened; a link to nothing is listed as *other*; a copy copies the link.
Nothing there walks a tree, so a loop is only somewhere you can keep going.
Junctions were not tried.

## Hidden and system files

**The web app shows everything the folder has**, files whose names begin with
a dot included. There is no switch. A setting called `show_hidden` is stored
and nothing reads it. Two things leave dot-folders out: the folder tree at the
side, and the indexer, so their contents are not searched. Windows' hidden
attribute is not looked at, so with a drive as the root, `$RECYCLE.BIN` and
`System Volume Information` would be listed. That was not tried.

**The native shell leaves hidden things out** until `Ctrl`+`H`, and the status
bar says how many. Hidden means Windows' hidden attribute, which
`$RECYCLE.BIN` and `System Volume Information` have; a name beginning with a
dot is not hidden there. Elsewhere it means a name beginning with a dot.

## Long paths on Windows

A Windows path longer than 260 characters is refused by much of Windows unless
the program asks in a longer form (`\\?\`) or the machine has opted in.

- **The native shell** lists, copies and renames at any length. Rust's
  standard library switches to the long form by itself, and the one call Sift
  makes directly, the rename that will not replace, does the same; a test on
  Windows renames at more than 300 characters. Its manifest also declares
  `longPathAware`. **What goes through the Windows shell was not tried at that
  length:** delete to the Recycle Bin, Open, Show in Explorer, and files on the
  clipboard. The Recycle Bin is known for refusing long paths.
- **The web app** uses Node's file functions, which use the long form by
  themselves. It has not been run on Windows at all, at any length.

## Network shares

- **A slow share cannot freeze the window.** Listing is in a worker, and a
  copy can be cancelled between one megabyte and the next.
- **The index can miss a change on a share, or see it late.** It is kept up by
  comparing each file's modified time and size with what was stored, every
  five seconds. A change that leaves both as they were is not seen: a tool
  that puts the old time back, or two writes inside one tick of a coarse clock
  (two seconds on FAT). And a share's client answers from a cache for a while,
  seconds on SMB and up to a minute on NFS by default, so a change made on
  another machine is seen when the cache lets go. The comparison is for
  equality, so a clock that is wrong on the other machine does not matter.
- **Tags on a share are in the database only**, where the share does not take
  streams or attributes. See [Backup and recovery](#backup-and-recovery).
- **The native shell does not delete on a network place.** There is no
  Recycle Bin there, and it does not delete outright.

None of this has been run against a share.

## Above 100,000 entries

The five budgets are stated for a folder of 100,000 entries, and measured
there. `node tools/bench-scale.mjs` measures the listing above that:

| Entries | List, to the worker and back | Sent to the page | Decode | Sort by name |
|---|---|---|---|---|
| 100,000 | 65 ms | 2.2 MB | 4 ms | 34 ms |
| 250,000 | 178 ms | 5.5 MB | 15 ms | 90 ms |
| 500,000 | 398 ms | 11.1 MB | 13 ms | 217 ms |

Medians of three warm runs, 2 CPUs, Node 22, on a memory file system, at
1.6.1. Empty files: a listing does not read sizes above 4,000 entries.

- **The cost is in proportion to the number of entries.** There is no cliff in
  what was measured.
- **The 200 ms budget for opening a folder is met at 100,000, nearly spent at
  250,000 before the page has done anything, and missed at 500,000.** The
  sort runs on the page's own thread, so at 500,000 a click on a column
  header holds the window for a fifth of a second.
- **A million was not measured.** The machine this was written on makes 350
  files a second on its disk, and its memory file system holds half a
  million. By proportion it would be about 0.8 s to list and 0.45 s to sort.
- **What was not looked at above 100,000 is the page.** A row is 34 pixels
  tall, so the list of a million entries is 34 million pixels tall, and
  browsers limit how tall an element can be at figures of that order. What the
  list does near that limit is not known.
- **Search is a different limit.** The vector index is an exact scan, right
  for a few thousand chunks of text. At a million chunks it needs an
  approximate index, which is not built
  ([SEARCH.md](SEARCH.md)).

## The two shells do not share anything live

The native shell does not talk to the engine and does not open its database.

- **Tags and colours reach it as a file**, made by
  `node tools/native-profile.mjs --dir FOLDER --out FILE` and read with
  `sift.exe FOLDER --profile FILE`. It is a snapshot: what is tagged in the
  web app afterwards is not in it until it is made again, and the native shell
  cannot change a tag at all.
- **The installed shell has no tags or colours.** The Start menu shortcut
  starts it without a profile, and nothing makes one for it.
- **Nothing the native shell does is in the web app's history.** Its deletes
  are in the Windows Recycle Bin and not in Sift's recycle area, and a file it
  moves is, to the web app, a file moved by another program.
