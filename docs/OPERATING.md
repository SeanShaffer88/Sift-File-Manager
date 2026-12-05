# Operating Sift

Where it keeps things, whom it answers, how to back it up, and where it stops.

This is about the web app: the engine and the browser shell, which run from
source with `npm start`. The native Windows shell is a separate program with a
page of its own, [native/README.md](../native/README.md); where the two differ
on something below, this says so.

Everything here was read out of the code or tried, at 1.7.0, on Linux. Where
something was not tried, it says that instead.

- [Where things are](#where-things-are)
- [The demo workspace](#the-demo-workspace)
- [History, pins, and scope](#history-pins-and-scope)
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
- [Editing in the preview pane](#editing-in-the-preview-pane)
- [The two shells do not share anything live](#the-two-shells-do-not-share-anything-live)
- [The Text Lab, the terminal, themes and the environment](#the-text-lab-the-terminal-themes-and-the-environment)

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
| How often tags are read back from the files | every 120000 ms; `0` for only when asked | `SIFT_TAG_SYNC_MS` |
| What turns text into vectors for the second retriever | `auto`: bge-small when `npm run fetch-model` has put it in the model folder and `onnxruntime-node` is installed, the built-in hashed encoder otherwise; `bge`, `hashed`, or `minilm` with a model you supply ([SEARCH.md](SEARCH.md)). An index made by one is emptied and built again under another | `SIFT_EMBED`, `SIFT_EMBED_MODEL` |
| Where the model is kept | `models/` beside Sift, so a portable copy carries it | `SIFT_MODELS` |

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
  the demo again. Until 1.7.0 that is what `npm run seed` did, without saying
  so: anything put in `workspace/` went with it.
- **To put the demo back as it came:** `git checkout -- workspace` restores the
  demo's own files, and `git clean -fd workspace` removes what was added. The
  100,000-file folder stays, because git ignores it; delete
  `workspace/Archive/bulk-100k` by hand.
- **To forget everything Sift knows:** stop it and delete `.siftdata/`. That is
  the tags, the colours, the settings, the index, the undo history and the
  recycle area.

With `SIFT_ROOT` set, nothing is ever seeded. Until 1.7.0 a first start with
`SIFT_ROOT` set spent two minutes writing the 100,000 files into the
repository's own `workspace/`, which nobody had asked for.

## History, pins, and scope

- **Visits.** Opening a folder records a visit — the folder, how many times,
  and when last — in a `visit_history` table in the database. It is what the
  palette's first screen lists as *Recent folders*, ranked by visits
  discounted by age, each with its last-visit time. Nothing is recorded for
  a folder that is merely painted again. Deleting `.siftdata/` forgets the
  history with everything else; there is no separate switch.
- **Pins.** A pinned folder is a path in one settings list (`pinned_paths`),
  in the order pinned. Pins are shown above the recent folders and are not
  aged out. Unpinning is the same action in the same places: the palette
  command, or the breadcrumb's right-click menu.
- **Scope.** The search view's scope — *this folder*, *subfolders*, *whole
  root* — is one decision the name filter and the content search share.
  *Whole root* means the managed root and its indexes, not the whole disk:
  nothing outside the root is searched. The name filter reads the name
  index, so it finds only what the index has seen, and its scan of a scope
  is capped (5,000 candidate rows); when the cap is hit the result says so
  rather than quietly looking complete.

## Local API security

The browser shell is a page that talks to a local HTTP server. Anything that
can talk to that server can do what the page can do, so this is what it can do
and who is let in.

**What the API can do.** Everything the app can, inside the root: list folders
and read files, copy, move, rename, delete to the recycle area, extract
archives, run organizing rules, change settings. And, since the slice that
added the terminal, run a command: `POST /api/term/run` runs what it is given
through the shell, as the person running Sift, with no list of allowed
commands. Its working folder is confined to the root, and a `cd` out of it is
refused, but a command is not a file operation — a command that names a path
outside the root can reach it. So the terminal widens what a caller who
passes the three rules below can do, from *act on the files in the root* to
*run programs as you*. It is behind the same guard as everything else, and
there is no separate switch for it. And one thing that is not
about files: `POST /api/address` starts a program. It starts one of seven by
name (`cmd`, `powershell`, `pwsh`, `wt`, `code`, `explorer`, a terminal), only
when the text names no place, with no shell in between, in a folder inside the
root. But it passes on the arguments it is given, and `powershell -Command …`
is a command. It can be turned off in Settings (*address commands*), and the
setting is itself an API call.

**The API answers only whoever has its token.** Sift makes one the first time
it starts, keeps it in the data folder as `token` (readable by its owner), and
prints a link that carries it: `http://localhost:5173/?token=…`. Opening the
link swaps the token for a cookie only this server's page can send (HttpOnly,
SameSite=Strict) and takes it out of the address. A script sends it in the
`X-Sift-Token` header. `SIFT_TOKEN` gives one instead of the file. Without
it, `/api/` answers 401 and the page says how to get in. The page's own files
(scripts, styles, icons) are served to anyone: they say nothing about yours.
In [`server/lib/auth.mjs`](../server/lib/auth.mjs), tested in
`test/auth.test.mjs`.

Before the token, three rules keep other machines and other sites out, in
[`server/lib/guard.mjs`](../server/lib/guard.mjs), each with tests over a real
socket in `test/api-guard.test.mjs`:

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
- **The root is checked when a request arrives, and the file is opened
  after.** A path is followed to where it leads, and refused if that is
  outside the root, so a link that is there when the request comes is no way
  out. One put in place in between is: see [Symbolic links](#symbolic-links).
  Until 1.7.0 the check was on the text of the path only.
- **A browser that sends neither header on a request from another site** would
  be let through. Every current browser sends `Origin` on such a request that
  changes anything; ones from before about 2020 do not all do so.
- **Plain HTTP.** On the loopback address that is the usual choice. On a
  network it is readable by anyone on the path.

**Putting it on a network.** `HOST=0.0.0.0` listens on every interface, and it
still answers only to this machine's own names until `SIFT_ALLOWED_HOSTS` adds
some: names separated by commas, where `.example.com` means any name ending so
and `*` means any name and any origin, which turns rules 2 and 3 off. The
token is still asked for; over a network it travels in the clear unless
something in front of Sift adds TLS. `npm start` says so when it starts this
way.

## Running more than one

**A second `npm start` on the same port** stops at once and says the port is in
use. It has touched nothing by then: the port is taken first.

**Two with the same data folder** are refused. The first takes a lock,
`sift.lock` in the data folder, with its process and port; a second, on any
port, stops at once and names the first, having touched nothing. A lock left
by a Sift that is no longer running (a crash, a killed process) is taken over.
Two on one data folder would share one database and one recycle area and each
run its own queue, which is why it is refused.

**Two with different data folders** on the same root share nothing but the
files, and the copy of each file's tags that is written into the file.

## Backup and recovery

Sift keeps two kinds of thing in its database: what you made, and what it can
make again.

| In the database | Also anywhere else? | If the database is lost |
|---|---|---|
| Tags: their names, nesting and colours | written into every file that has the tag, where the volume allows | **read back from the files**, for every tag that is on a file. A tag that is on no file is gone. See below |
| The note on a tag | no | **gone** |
| Which file has which tag | written into the file, where the volume allows | **read back from the files.** Gone for files on a volume that would not take the copy |
| Folder colours | no | **gone** |
| Settings, sessions, organizing rules, folders left out of the index | no | **gone** |
| The operation history and the undo ledger | no | **gone**, and with it undo, and restoring from the recycle area through the app |
| What the palette remembers | no | gone |
| The search index, the name index, folder sizes | made from the files | rebuilt: *Rebuild the search index* in the palette |

### What "the tag lives in the file" means, exactly

When a tag is put on a file or a folder, Sift also writes its list of tags
into the file: the NTFS stream `sift.tags` on Windows, the extended attribute
`user.sift.tags` elsewhere. It looks like this:

```
{"v":2,"app":"sift","at":1764633600000,"tags":["Project/Acme/Invoice"],"colors":{"Project/Acme/Invoice":"#ffc061"}}
```

The paths of the tags, and the colour each had when this was written. Files
written before 1.7.0 have `"v":1` and no colours, and are read the same way.
That copy travels with the file when anything renames or moves it on the same
volume.

Until 1.7.0 the copy was written and never read, and the database, which finds
a file's tags by its path, was never told when a path changed. A tagged file
that was renamed showed no tags, even when Sift renamed it. Now:

**What Sift moves keeps its tags, on any volume.** A rename, a move, a delete
into the recycle area and the way back out, the undo and the redo of each, a
bulk rename, an organizing rule: the database's record goes where the file
goes. A folder takes the tags of everything in it, its colour, and its
exclusion from the index. This needs nothing from the volume. A move to
another drive, which is a copy and a delete, writes the file's copy again
where it lands.

**A copy made by Sift has the tags of the original**, in the database and in
the file, and a copied folder has the original's colour.

**What another program moves is found again by what it carries.** Sift reads
the copies back out of the files:

- when it starts;
- every two minutes after that (`SIFT_TAG_SYNC_MS`), and never more often
  than twenty times as long as the last pass took;
- a second or two after something changes in the folder on screen;
- when a file is previewed, for that file;
- when asked: *Tags: read back from the files* in the palette, or the button
  in Settings.

A file carrying tags at a path the database has nothing for gets them in the
database. The page draws the list again when that happens. Until the pass has
run, a file another program moved shows no tags.

**A lost database is rebuilt from the files** by the same pass: the tags'
names, their nesting, their colours, and which file and folder has which. Not
the notes on tags, not a tag that is on no file, not folder colours, and not
anything for files on a volume that would not take the copy.

**A file that has lost its copy is given it again.** A program that saves by
writing a new file and renaming it over the old one leaves the name and drops
the copy. The database still has the tags, by the path, and the next pass
writes them back into the file.

What it will not do:

- **It does not forget.** When a file another program moved is found at its
  new place, the database's record at the old place stays. So does the record
  of a file another program deleted. From here those look the same as a drive
  that is not connected. The pass counts them, and *Tags: forget files that
  are gone* in the palette deletes the records, after saying how many.
  **Until then, a new file made at the old place is taken for the old one**
  and shows its tags. Sift knows a tagged file by where it is and by what it
  carries, and not by what it is.
- **It does not settle an argument.** Where the database and the file both
  say something about a path and differ, both are left as they are and the
  path is counted. The exception is a file Sift itself failed to write to: a
  tag taken off a file that another program had open, say. There the database
  is known to be the newer, and the file is put right when it can be.
- **A deleted tag stays deleted.** Deleting a tag writes the files that had it
  again, without it, and the deletion is remembered, so that a file it could
  not reach does not bring the tag back.
- **A copy made by another program** has the tags if that program copies the
  stream or the attribute with the file. Explorer does, on NTFS. `cp` does
  not unless told to (`--preserve=xattr`), and neither does anything that
  sends a file through a zip, an e-mail, a sync service or Git.

**Where the copy cannot be written, the database is the only copy**, and tags
follow a file only when Sift is what moves it. That is a network share, a FAT
or exFAT volume, any file system without streams or attributes. The settings
pane says which layer is in use, and
`SELECT path_key FROM tag_assign WHERE portable = 0` lists the files.

What it needs and costs, as tried:

- **On Linux the pass is one `python3` process** that walks the root, because
  Node cannot read an extended attribute. Without `python3` nothing is read
  back, the pass says so, and tags follow only what Sift moves. Writing one
  file's copy uses `setfattr` where it is installed and `python3` where not.
- **It reads every file under the root**, apart from `.git` folders and the
  recycle area. Here, on ext4, 100,082 files took 0.33 to 0.39 seconds a
  pass, and 1.6 seconds the first time, before the system had the folders in
  memory. Almost all of that is in the `python3` process: Sift's own share
  was under 10 ms. A root of a million files was not tried.
- **On Windows** a stream is read as a file named `name:sift.tags`, by Node.
  **None of this has been run on Windows**, and none of it on macOS, where
  the Python that ships cannot read or write an extended attribute and so
  the database is the only copy.

To see a file's copy: `getfattr -n user.sift.tags FILE` on Linux,
`Get-Content FILE -Stream sift.tags` in PowerShell.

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

**It has been 3 in every release, 1.0.0 to 1.7.0.** No table has changed shape.
1.5.0 added tables (folder sizes, what the palette remembers, the name index,
organizing rules) that are made where they are first used and changed none
that existed.

So **a database from any release opens under any other**, upward or downward,
and nothing is migrated because nothing needs to be. A 1.1.0 database was
opened under 1.7.0 to check, and a test pins the tables to the number
(`test/schema.test.mjs`): changing a table without raising the number fails.

What happens when a table does change, from 1.7.0 on:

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
not use the system's trash and cannot be told to. Deleting for good is a
second step: emptying the area.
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
- **Nothing empties it but you.** *Empty the recycle area* in the palette, or
  the button in Settings, says how many files it holds, how much space, and
  from when, and then deletes all of it or only what was deleted more than 30
  days ago. That cannot be undone, and the deletes it removes can no longer be
  undone either: their steps in the undo history say *the recycle area was
  emptied*. There is no limit of size or age, and nothing is emptied on a
  timer, so deleting does not free disk space until you do this. Until 1.7.0
  there was no command, and the only way was to remove the folders by hand.
  It is refused while an operation is running.
- **A deleted file keeps its tags there**, and has them when it is restored.
  Emptying removes them with the file.
- **Over the API:** `GET /api/trash` for what it holds, and
  `POST /api/trash/empty`, with `{"older_than_days": 30}` to keep what is
  newer.
- **Between drives** a delete is a copy into the recycle area and then a
  removal of the original, so it takes as long as the copy.

## Symbolic links

In the web app:

- **A link is listed with a `link` chip**, in folders of up to 4,000 entries,
  which is as far as a listing reads what each entry is. It is listed as a
  file whatever it points at: a link to a folder is not opened as a folder
  from the list.
- **Nothing that walks the tree follows a link**: not the folder tree, the
  indexer, the name index, a folder's size, the pass that reads tags, or the
  making of a zip. So a loop of links cannot trap them, and what is behind a
  link is not indexed, searched or archived.
- **A copy copies the link**, not what it points at. A rename renames the
  link, and a delete moves the link into the recycle area. What it points at
  is not touched.
- **A path that goes through a link is followed only to somewhere inside the
  root.** Typing `/link/sub` lists what the link points at if that is inside
  the folder Sift manages. If it is outside, the answer is *that path leads
  outside the folder Sift manages, through a link*, for listing, reading,
  previewing, tagging, making a folder, and for copying or moving into it. A
  link that points at nothing is not written through either.

Until 1.7.0 the last of these was the other way round. The root was enforced
on how a path was written and not on where it led, so a link inside the root
that pointed outside it gave the app, and the API, the outside: to list, to
read, to write into and to delete from. Making a zip of a folder followed the
links in it, too.

What is left: the check is made when the request arrives, and the file is
opened afterwards. A link put in place between the two is not caught. That
needs a program on this machine that is already writing in the root. And
junctions, on Windows, were not tried.

In the native shell a link is shown as what it points at, so a linked folder
can be opened; a link to nothing is listed as *other*; a copy copies the link.
Nothing there walks a tree, so a loop is only somewhere you can keep going.
Junctions were not tried.

## Hidden and system files

**The web app leaves out names that begin with a dot** until `Ctrl`+`H`, in
the list and in the folder tree, and the status bar says how many a folder is
hiding. *Show / hide hidden files* in the palette and a switch in Settings do
the same, and the choice is kept. Until 1.7.0 everything was listed: the
setting was stored and nothing read it. The indexer leaves dot-folders out
whatever the switch says, so their contents are not searched.

Hidden means the dot, on every system. Windows' hidden attribute is not looked
at, because Node does not read it: with a drive as the root, `$RECYCLE.BIN`
and `System Volume Information` would be listed. That was not tried.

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
1.7.0. Empty files: a listing does not read sizes above 4,000 entries.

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

## Editing in the preview pane

The preview pane can change files in exactly two ways, both narrow:

- **Text edit.** Only a file the editor may open: not binary, not over
  1 MB, not read-only. Saving writes a temporary file in the same folder
  and renames it over the original, keeping the file's permissions. If
  the file's modified time is not the one the editor loaded — it changed
  on disk in between — the save is refused and nothing is written. An
  edit is not an operation: it does not go through the queue and cannot
  be undone from the history. The file's own undo is whatever copy you
  keep.
- **Image edit.** Rotate, flip, resize and crop happen on the page's
  canvas and are saved as a **new file** beside the original, as PNG,
  JPEG or WebP. The original is never overwritten, and neither is
  anything else: a name that is already taken is refused. The edited
  copy crosses the API as base64, which caps it at about 3 MB.

Everything else in the previewer only reads: chunked text, hex pages,
highlighting, find, and compare.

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

## The Text Lab, the terminal, themes and the environment

Four panels that came together, in one slice. All four are behind the guard
above; the terminal is the one that changes what the guard is guarding.

**The Text Lab** (`server/lib/textlab.mjs`) is a registry of 84 transforms
and nothing else: the panel renders itself from the registry, a pipeline
runs steps in order, and the tests run every entry. Text comes from the
previewed file, the selection, or a paste, up to 1 MB at a time. Output is
copied, or saved as a new file in the folder on screen; a name that is taken
is refused with a 409, so the Lab cannot overwrite anything. A step that
fails stops the pipeline and is named in the answer.

**The terminal** (`server/lib/terminal.mjs`) is not an interactive
terminal: no pseudo-terminal exists without a native helper, and there are
no dependencies here. A command is run whole, through the machine's shell,
as the person running Sift, and its output is streamed back as lines of
JSON (`POST /api/term/run`); `POST /api/term/kill` stops it, and stopping
stops the process group, not only the shell. One command at a time. The
working folder is kept by the server, starts at the root, and `cd` is
answered by the server: the target is followed to where it leads and
refused if that is outside the root, so a link is no way out. What is *not*
confined is the command: it can name any path on the machine, as any
terminal can. [Local API security](#local-api-security) says what that
widens.

**Themes** (`server/lib/themes.mjs`) are variable sets. The variables a
theme may set are the 24 in that file, with what each one colours; dark and
light live in the stylesheet, Midnight and Sepia are variable sets shipped
with the engine, and a custom theme is one pasted into Settings, stored as
the `custom_theme_css` setting beside the `theme` setting. A paste is read
by `parseThemeCss` before anything is done with it: an unknown variable or
a value that is not a plain colour refuses the whole paste, the page is
told why, and the theme in use is kept. The page applies a theme by
building a stylesheet from the values — for a built-in, from the values in
the engine; for a custom one, from the values the reader returned — so the
paste itself is never in the page.

**The environment inspector** (`server/lib/env.mjs`) answers
`GET /api/env` with the server process's environment, sorted by name. A
name matching `KEY`, `TOKEN`, `SECRET` or `PASSWORD`, in any case, is
answered with `hidden: true` and no value: the value is not in the
response, so it is not in the page, a network log, or a screenshot. The
test puts values in secret-named variables and looks for them in the
answer. A variable whose *name* is innocent and whose value happens to
hold something sensitive is shown as it is: the rule is the name, and it
is the rule a person can check.
