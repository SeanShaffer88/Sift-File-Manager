# Findings

What was found by measuring or by reading, and not by assuming. This is the
part of the project that explains the rest of it: each of these looked like
success until somebody asked what it was computed from, or tried it.

It was a section of the README until 1.7.0, and it will grow. Findings about
the native shell are in [NATIVE.md](NATIVE.md), under *What was found along the
way*: there are thirty of those, and the best of them is that Windows
deletes a file for good after saying it will recycle it.

- [By measuring](#by-measuring): 1.0.0
- [By writing down how it works](#by-writing-down-how-it-works): 1.7.0
- [By fixing what that found](#by-fixing-what-that-found): 1.7.0
- [By a test that failed once](#by-a-test-that-failed-once): 1.8.0
- [The pattern](#the-pattern)

## By measuring

Each is in the code with a comment explaining it, and the retrieval one has a
test that fails without the fix.

1. **`localeCompare` with per-call options.** Sorting 100,000 names with
   `a.localeCompare(b, undefined, {numeric:true})` took **493 ms** — a frozen
   window on every folder open and every sort. A cached `Intl.Collator` does the
   same job in **26 ms** (19×). The p99 frame cost while that sort ran fell from
   **555 ms to 3 ms**; the steady-state p99 during scrolling is 5.8–6.2 ms, which
   is the number in the README's table.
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

## By writing down how it works

1.7.0 set out to document things: whom the server answers, where the database
is, what a cancel leaves. Each of these was found by opening the code to write
one sentence about it, or by writing the test the sentence needed.

1. **The server answered anyone.** It listened on every network interface, with
   no password and no check of who was asking, and one of its routes starts a
   program with the arguments it is given. So any machine that could reach
   port 5173, and any web page open in a browser on the same machine, could
   run a command as the user. The README said *local-first* and *zero outbound
   calls*, both true, and neither is about calls coming in. It now listens on
   this machine only and answers its own page only
   ([OPERATING.md](OPERATING.md#local-api-security)). Releases 1.0.0 to 1.6.0
   have the hole.
2. **A new folder could be made outside the root.** Every path the API takes
   is checked against the root, and then `POST /api/mkdir` joined a name onto
   the checked path. The name `../..` was a name.
3. **A cancelled copy was not cancelled.** Stopped in the middle of a file, it
   was recorded as *failed*, with the error `cancelled`, and the part already
   written stayed in the destination under the file's own name. The README
   said "a cancel that actually cancels", and there was a test. The test
   cancelled an operation that did not exist, by an id it had made up, and
   accepted either *cancelled* or *done*. The first test to cancel a real copy
   failed at once.
4. **Tags do not follow a file.** The tag is written into the file, and the
   copy does travel with it. But the list on screen comes from the database,
   which knows a file by its path, and nothing updates the path or reads the
   copy back. A tagged file moved by Sift itself shows no tags where it
   arrives. The claim "tags survive a move" was true of the bytes and not of
   the product. It is fixed in the same release: the record follows what Sift
   moves, and the copies are read back
   ([OPERATING.md](OPERATING.md#what-the-tag-lives-in-the-file-means-exactly)).
5. **`npm run seed` deleted the folder it was seeding.** It began by removing
   the whole of `workspace/`, which is also where anyone trying Sift puts
   their files. Found by running it, for the benchmark, on a workspace that
   had a file in it the generator does not make. It now adds what is missing
   and deletes nothing.
6. **A second Sift damaged the first one's history before it failed.** Started
   on the same data, it marked every operation the first had running as
   *interrupted by restart*, and only then found the port in use. The port is
   now taken first.
7. **The schema's version number was written and never read.** A database of
   any version was stamped with the current one and opened. Harmless, because
   no table has changed since 1.0.0, and the reason to fix it before one does.
8. **A setting and a flag that nothing reads.** `show_hidden` is stored and
   sent to the page, and the page shows every file regardless. `Alt`+`Space`
   opens "the launcher", which sets a flag called `launcher` that is never
   looked at: it is the palette. Neither is a bug. Both were documented as
   features. The setting is read now.
9. **"Seeds a demo workspace on first run" was not what happened.** The demo
   comes with the repository, so a first run seeds nothing. With `SIFT_ROOT`
   pointing somewhere else, a first run did seed: 100,000 files, into the
   repository, for two minutes.
10. **No run of CI ran the engine's tests.** The workflow ran the four test
    files the native shell depends on. The rest ran on the machine they were
    written on, by hand. They pass on GitHub's machine too, as of the first
    time they were run there.
11. **The benchmark's "server heap" is not the README's "memory".** The
    headless run reports 41 MB where the README's table says 11 to 20. Both
    are right. The headless process does the page's work as well as the
    server's, five times over, and the README's row is from the app. A check
    that compared the two would have called it drift, so the documents now
    say what each run measures ([BENCHMARKS.md](BENCHMARKS.md)).

Four of these were live faults, and the rest were documents saying something
the code did not do. None was found by a test that existed.

## By fixing what that found

Making tags follow a file meant writing the first tests that go the way the
page goes: through the server's routes, over a socket, to the engine. Every
test of a file operation before that called the engine directly. Five more
things turned up, most of them in the gap between the two.

1. **A rename moved the file to the top folder.** The page sends the path and
   the new name. The route put the new name through the check it gives a
   path, which made it a path in the root, and the engine, handed a whole
   path, moved the file there. Renaming `/docs/deep/draft.md` to `final.md`
   produced `/final.md`. The page then listed the folder the file had been
   in, without it, and said *Renamed*. Every release has this. The engine's
   own test of renaming passed all along, because it handed the engine a
   name. It was found by the first test to rename a tagged file through the
   route and look for its tags.
2. **A link inside the root was a way out of it.** This one was known, and
   written down as a limit: the root was enforced on how a path is spelt.
   Writing the test for the fix showed how far it went. Through a link that
   pointed outside, the API listed, read, made folders, copied in, and
   deleted. And making a zip of a folder followed every link in it, so a link
   to anywhere put what it pointed at into an archive inside the root.
3. **A removed tag would have come back.** Reading tags back from files has a
   failure of its own, found by asking what happens when a write fails. Take
   the last tag off a file that another program has open: the database
   changes, the file's copy cannot be, and the next pass finds a file
   carrying a tag the database has no record of, which is exactly what a file
   moved in from elsewhere looks like. The same for a deleted tag and a file
   the deletion could not reach. Both are remembered now. This was caught
   before it was released, which is the only finding here that was.
4. **The queue chip in the status bar did nothing.** It called a command by a
   name no command has. Found by adding a chip beside it.
5. **A test started the server on the demo workspace**, with the real
   database. That was harmless while the server only read. With a pass that
   writes a file's lost copy back, running the tests wrote into five of the
   demo's files. The pass is off in that test.

The first is the one to dwell on. It is the most ordinary thing a file manager
does, it was wrong in every release, and it looked like success: a toast that
said *Renamed*, and a list without the old name in it.

## By a test that failed once

1.8.0 merged work on the search engine, and the tests passed. Run again a
minute later, with nothing changed but a document, two of them failed. It
would have been easy to run them a third time and move on.

**A pass over the tags failed when the indexer saved something at the wrong
moment.** The tag code made each of its changes inside a savepoint. A
savepoint that begins a transaction begins one that reads first and asks to
write later, and SQLite refuses that write at once, with *database is locked*,
if another connection has committed in between: what was read is no longer
what is there. Waiting would not help, and the wait that is configured, eight
seconds, is not begun. The indexer has a connection of its own and commits all
the time. So reading tags back from the files, deleting a tag, and forgetting
files that are gone could each fail, and say so; and taking in the tags of one
file when it is previewed could fail and say nothing. Nothing was lost by it:
the next pass, two minutes later, did the work. It is in 1.7.0.

The rest of the engine asks to write before it reads (`BEGIN IMMEDIATE`), and
the tag code now does. With the old way put back, a test that makes such a
change while another connection keeps committing fails five times in five.

It had not been seen because the indexer has to commit inside a window of about
a millisecond. In the runs made before the merge it never did. After it, the
test that goes through the server's routes failed about one run in ten here.

**And the test of the fix failed once too**, on the run that was to publish
1.8.0. It made its changes beside a thread that kept committing, and to be sure
that thread had really been writing, it held it to twenty commits. Twenty was
what one machine did. CI's gave it twelve, the job failed, and the release was
published from a second run of that job. A number that says how fast a machine
is does not belong in a test of what is true. The property is now held by a
test with no thread and no clock in it: while a change is being made, another
connection that tries to write is refused. The test with the thread stays,
and no longer counts against a clock: it goes on until both sides have done
enough, and fails at once, in about a tenth of a second, with the old
beginning put back. The new one fails in about a hundredth.

## The pattern

That one, the last of *By measuring*, names it: **the numbers in this build that were wrong were
all wrong by substitution, not by arithmetic**. Cosine normalised against the
query's own best match. A percentile over four samples. A size column showing
`0 B` for a value that had not arrived yet. None of them crashed, all of them
looked like success, and each was found by asking "what is this number actually
computed from?" rather than by asserting it should be lower.

The first 1.7.0 findings are the same pattern in prose. *Local-first* stood in for
*private*. *The tag is in the file* stood in for *the tag follows the file*.
A test that could not fail stood in for a cancel that worked. The remedy was
the same too: say exactly what the thing does, and see whether the sentence
survives being written.
