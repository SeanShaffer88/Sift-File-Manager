# Roadmap

What comes next for Sift, in order, beginning with what the latest release
has not had. This is the one list; the other documents point here. It is a
plan and not a promise: nothing on it has a date.

## Decided, and done

**The staged feature batch is built, in three slices.** A long list of
features was picked in stages rather than in one batch, so that each slice
could be gated on its own: navigation first, then the previewer, then the
tools. All three are merged. Slice 1 (navigation, pins, the regex filter
and one scope) came in as PR #18, and slice 2 (the previewer: chunked
text, editing, compare, hex) as PR #21, the resolved replacement for
PR #19. Slice 3 is the Text Lab (84 transforms in one registry, chained
as pipelines), the terminal panel (one command at a time, its working
folder confined to the root, and honestly not an interactive terminal),
themes as variable sets (two built in beyond dark and light, and a custom
one pasted and read before it is trusted), and the environment inspector
with secrets masked by name; it was built as PR #20 and merged after its
conflicts with the other two slices were resolved, keeping all three.
All of it is released in 1.9.0, and the page half of all three slices is
Unverified in a
browser, as the list below has said of every slice since 1.7.0: the
engines are tested and their routes were exercised against a running
server, and no browser drove the page.

**`dnd.rs` is deleted.** The native core had two drag-and-drop state machines
and the window used one. The decision, in a line: *`native/nodeps/core/src/dnd.rs`
and its tests go; the dragging in `state.rs` stays.* 1.7.0 carries it out.

It is this way round because the one in `state.rs` is the one that is
released, wired to the window and tested through the window's own input, and
its rules are Explorer's: a drag onto another drive is a copy. `dnd.rs` came
in 1.5.0 from work done at the same time, had 13 tests and nothing calling
it, and moved across drives. Building the window again on top of it would
have changed nothing a person could see. What it had that the other does not
is a drop written down as a plan before it is carried out; if that is ever
wanted, it is in the history, one commit to bring back.

A draft pull request that wires `dnd.rs` to the window (#13) had nothing to
wire. Its drag wiring was dropped when it was merged up to 1.7.0; what it
carried that still applied — the concrete encoder seam and an independent
benchmark re-run — was kept, and the rest followed this decision.

**The setup program is CrimsonInstall.** Sift had a setup program of its own:
two crates, the Win32 behind them, and 69 tests. The decision, in a line: *the
setup program is made by
[CrimsonInstall](https://github.com/SeanShaffer88/CrimsonInstall), from a
release of it pinned by its SHA-256; `native/setup` and `native/nodeps/install`
go.* 1.8.0 carries it out. It is this way round because its author has one
installer for all of his programs, and asked for Sift to use it. What the old
one did that this one does not is in [NATIVE.md](docs/NATIVE.md), under *The
setup program*. If it is ever wanted, it is in the history, one commit to
bring back.

## The staged feature batch (web app)

A long feature list was picked in three slices, in this order.

**Slice 1 — navigation, filter, and scope — is built** (merged, PR #18):
the address-bar dropdown of pinned and recently visited folders with their
visit times, a right-click menu on a breadcrumb with that folder's history
and a cascading submenu of its child folders, pinned paths, a name filter
with a regex mode (live validation, a case toggle, an insert-pattern menu),
and one scope — this folder / subfolders / whole root — shared by the name
filter and the content search. "Whole root" is the managed root and its
index, not the whole disk.

**Slice 2 — the previewer — is built and merged** (built on its own branch
as PR #19, based on main so it and slice 1 could be reviewed apart, and
merged as PR #21, its resolved replacement). Text previews load a chunk
at a time with find-in-preview; a hand-rolled tokenizer colours code for
seven languages plus JSON, honestly bounded; text can be edited in the pane
under guards (binary, size, read-only, changed-on-disk) with an atomic
save; images can be rotated, flipped, resized and cropped on the page's
canvas and are saved only as new files; two files can be compared in the
pane — a line diff for text, side by side for images, an honest byte
answer otherwise; and a hex view pages any file's bytes 8 KB at a time.
What a browser makes of the pane is Unverified: the engine and the routes
are tested, no browser drove the page.

**Slice 3 — the tools — is built and merged:** a text lab of chained
transforms in the previewer, a lightweight terminal, custom stylesheet
themes, and an environment-variable inspector — built on its own branch
(PR #20) and merged after its conflicts with slices 1 and 2 were resolved,
keeping all three. The text lab overlaps DevTextTools, its author's
separate all-in-one text program; that overlap is why it came last.

**Live refresh is built.** The folder on screen is watched, and when another
program changes it, Sift reads it again by itself. It was item 7 of the list
below, taken out of order, and the reason is plain: items 1 to 3 need
Windows' own drag-and-drop and menu interfaces written by hand, and none of
that can be tested without a window, where live refresh is the first item
that could be built and tested whole in the core. The watch is an effect
like any other and the change an event like any other, and the re-read is
the one `F5` already makes, so the filter, the selection and the scroll are
kept the way a manual reload keeps them. On Windows the watch is
`ReadDirectoryChangesW` on a thread of its own; a burst is gathered against
a clock — quiet for a quarter of a second, never longer than two — and too
many changes at once are answered with a full re-read, which is all a
re-read ever is. A watch that cannot be opened, or that fails, is written
in the log and nothing more: `F5` works as it always did, and nothing
polls. It is released in 1.10.0, and what the Windows watch
does in a real window is Unverified, as everything here has been until a
person sees it.

**The Win32 that only the old setup program called is gone.** The functions
in `sift-platform` that write the registry, make a shortcut and find the
user's folders are deleted, with their tests: a search of the workspace
found nothing calling them but those tests, which is what `dnd.rs` was.
The dialog beside them stays: `sift.exe` uses it. So does the one registry
read the Recycle Bin's size check needs, which was never one of the
writers. This too is on the branch, unreleased.

## To replace OneCommander, offline

Asked for on 2026-12-03: everything a OneCommander user would look for,
with nothing that needs the internet. The list it came with was checked
against Sift and against the rules at the end of this file. Anything that
changes files goes through the operation queue and undo, like every other
change, and makes new files rather than replacing old ones.

**Already in Sift:** list, column and dual-pane layouts; tabs; a folder
tree; sorting; the name filter and content search with three scopes; the
previewer (highlighting, find, edit, hex, compare, picture editing); bulk
rename with numbering, which also changes extensions; copy, move, delete to
a recycle area, undo and redo; ZIP made and opened, tar opened; a disk-usage
treemap; organizing rules; pinned and recent folders; themes as variable
sets; the Text Lab; a one-command-at-a-time terminal; the environment.

**In groups.** Each group is its own piece of work.

1. *Files, deeper.* **Released in 1.11.0.**
   - Duplicate in place (`Ctrl`+`D`): "name (2).ext" beside the original,
     then (3), whatever is free; undone like a copy.
   - A ZIP named by the person, and a name that is taken is refused. Until
     now a second ZIP wrote over the first, always called `sift-archive.zip`.
   - What a file is, from its first bytes, shown in the preview, with a
     warning when its name disagrees: a JPEG called `.png`, a program called
     `invoice.pdf`, or text called `.pdf`.
   - Modified and accessed dates, and read-only, shown and changed, with the
     old values kept for undo. The created date is shown and not changed:
     Node has no call for it.
   - The name filter takes size and date words: `larger:10mb`,
     `smaller:500kb`, `newer:7d`, `older:1y`, `after:2026-11-01`,
     `before:2026-12-01`, alone or with a name.
   - Making a tar, plain or gzipped, as well as a ZIP: the name chosen says
     which (`.zip`, `.tar`, `.tar.gz`, `.tgz`). Long names go in pax headers;
     Windows' own `tar.exe` reads and unpacks what Sift writes, in a test.
2. *Split, merge, checksums.* **Released in 1.11.0.**
   - Checksums: SHA-256 at once, SHA-1, MD5 and SHA-512 on asking, each
     copied with a click; a pasted sum is checked, bare, as a line or a
     whole SHA256SUMS list, or BSD style.
   - Split a file into parts of a chosen size, named `name.ext.001` and on,
     as 7-Zip and Total Commander read them, with `name.ext.sha256` beside
     them. The original stays.
   - Join, from any part: written under a temporary name, checked against
     the sum, and kept only when it matches; a name that is taken is
     refused.
   - Merge text files into a new one, in the order listed, with a line
     break, a blank line, a header with each name, or nothing between them.
     A file of bytes is refused: that is what Join is for.
   - Each is an operation with undo that removes what it made.
3. *Folder compare and sync.* **Released in 1.11.0.**
   - *Compare and sync folders…*, from the palette (the two panes of dual
     pane) or a folder's menu: only left, only right, different (and which
     side is newer), a file against a folder, and the same if asked; by size
     and date, or by contents.
   - Sync one way or both, with each row ticked or not; both ways, the newer
     wins, and two that differ with neither newer are left to a person.
   - A file that would be replaced, and what is only on the target when
     asked, go to the recycle area first; nothing is overwritten or deleted.
     The steps are shown before anything runs, and the whole sync is one
     operation with undo.
   - A file against a folder is never synced, nor what is in that folder;
     two folders inside each other are refused.
4. *Encryption.* **Released in 1.11.0.**
   - *Encrypt with a password…* makes `name.ext.enc` beside the file
     (AES-256-GCM, the key from scrypt at 32 MB of memory a guess, both in
     Node itself); *Decrypt…* makes a new file again. The original stays
     until a person removes it.
   - A wrong password, or one changed byte anywhere in the file or its
     header, is said and keeps nothing: the result is written under a
     temporary name and kept only when GCM's check passes.
   - The password is in the request's body only. It is not in the
     operation's record, the history, the live list or the database, and a
     test reads all four for it.
5. *System and drives.* **Released in 1.11.0.**
   - *System and drives* (palette): the processor and its use, memory, how
     long the machine has been up, what Sift itself takes, and every drive
     with its free space, read again every two seconds while open, from
     Node's own `os` and `statfs`.
   - *Disk cleanup…*: what programs leave behind (`.tmp`, Office and
     LibreOffice lock files, `Thumbs.db`, `.DS_Store`, unfinished
     downloads), empty folders, and large files not changed for a long time,
     with the size and age chosen. Inside Sift's root only. Nothing goes
     until it is ticked, and then to the recycle area, with undo.
   - Defragmenting is the system's own job: on Windows the panel opens
     *Optimize Drives*, and Sift does nothing to a drive itself. Not pressed
     in a test: it opens a window on the desktop.
6. *Themes and layout, further.* **Released in 1.11.0.**
   - *Save the look as a theme…* (Settings) keeps every colour on screen,
     whether it starts from the dark or the light, and the density, layout
     and preview pane, by name.
   - Shared as a file: `name.sift-theme.json`, written into the folder on
     screen, never over another file; used from its own menu (*Use this
     theme*) or imported in Settings. A file is checked as a pasted theme is:
     known variables, plain colours, and what the page applies is rebuilt
     from the checked values.
   - Fixed on the way: a theme's colours lost to the light theme's own, so
     Sepia, and any theme built on the light, showed the plain light
     colours. Seen in a browser, before and after.
7. *Scripts and batches.* **Released in 1.11.0.**
   - *Run a command on it…* (a file's menu) and *Scripts, batches and
     schedules…* (palette): a command over the selection, once per file in
     its own folder, or once in the folder on screen; the output of each,
     with its exit code, as it runs.
   - `{path}`, `{name}`, `{stem}`, `{ext}`, `{dir}` and `{rel}` reach the
     command as quoted environment variables, never as text the shell reads:
     a file named to run a second command is a name and nothing else, and a
     test names one so.
   - One batch at a time, five minutes at most for each file, *Stop the
     batch* stops the program as well as its shell (on Windows with
     `taskkill /T`, which the 1.9.0 terminal now does too), and Sift's token
     is not in a command's environment, nor the terminal's.
   - Scripts saved by name; schedules every so many minutes or daily at a
     time, in a folder. They run only while Sift is running, and say when
     they last ran and how it went. A scheduled script runs once, in its
     folder, so it may use `{dir}` only.
   - It waited for the token (item 1 of the engine list below), which is now
     built: until then the API answered any program and any user of the
     machine, and a script runner would have let them run anything.

**Not taken as written:** the list also named a command-line file explorer,
which OneCommander is not; "file signature setting", which would rewrite a
file's first bytes and would damage it; and defragmenting, which is the
operating system's job (see group 5).

## A fault 1.8.0 was released with

**CrimsonInstall does not remove all of what it installed.** Its
`Uninstall.exe` removes Sift's files and leaves Sift in the list of installed
apps and in the Start menu ([NATIVE.md](docs/NATIVE.md), item 29). The setup
program, run with `--uninstall`, removes the rest. It is in CrimsonInstall
0.8.0 and 0.8.1, and is CrimsonInstall's to fix: the uninstaller has the right
name in its plan and uses another.

It was to stop the release. Its author, told of it, asked for the release, and
1.8.0 has it, written into its notes. 1.9.0 is packed with the same
CrimsonInstall and has it too, written into its notes the same way, and so are
1.10.0 and 1.11.0. CI expects it for as long as
`native/crimsoninstall.json` lists it. When there is a CrimsonInstall without
the fault, the pin moves to that, the fault comes off the list in the same
change, CI will have checked that it is gone, and that is a release of its
own.

## Where things stand

| | |
|---|---|
| Latest release | **1.11.0.** The web app takes most of what a OneCommander user looks for, offline: duplicate, named ZIPs and tar archives, a file's real type, dates and read-only changed, size and date words in the filter; checksums, split and join, text files merged; two folders compared and synced with undo; a file encrypted with a password; system and drives, and disk cleanup; commands run over a selection, saved scripts and schedules; themes saved by name and shared as files; a limit for the recycle area. The API asks for a token, and one Sift runs to a data folder. Search can use BAAI/bge-small-en-v1.5 on the CPU, with sqlite-vec, as optional add-ons, and file and folder names count as a third list. The native shell is 1.10.0's, unchanged, and removing it leaves Sift in the list of installed apps (above). Most of the new page work was run in a browser on Windows before release; the sentence model has not run with its real weights. |
| The release before | **1.10.0.** The native shell watches the folder on screen: when another program changes it, Sift reads it again by itself, the way `F5` reads it, so the filter, the selection and the scroll are kept. A burst of changes is one re-read. The web app is 1.9.0's, unchanged. The platform code the old setup program left behind is gone — the registry writers, the shortcut maker and the user-folder finder, with their tests; the dialog stays. Removing Sift leaves it in the list of installed apps (above). Its release is handed out two ways — the setup program, and a PortableApps portable installer of the same program, built in the same workflow run. The Windows watch ran in CI, and nobody has seen a live refresh happen in a real window. |
| Before that | **1.9.0.** The web app, in three slices: the address bar remembers where you have been and folders can be pinned, a step of it has a right-click menu with that folder's child folders under it, the filter takes regular expressions, and one scope — this folder, subfolders, whole root — is shared by the filter and the search. The previewer loads text a piece at a time, colours code, edits under guards, finds within itself, edits pictures only into new files, compares two files, and shows any file as hex. And a Text Lab of 84 transforms that chain, a terminal that is not an interactive one and cannot leave the folder Sift manages, themes as variable sets (Midnight and Sepia beyond dark and light, and your own, checked before it is trusted), and the environment with its secrets masked. The native shell is 1.8.0's, unchanged, and removing it leaves Sift in the list of installed apps (above). Its release is handed out two ways — the setup program, and a PortableApps portable installer of the same program, built in the same workflow run — where every release before it had the setup program alone. None of the new page work had been run in a browser when it was released. |
| Earlier | **1.8.0.** The setup program is made by CrimsonInstall, where it was a program built here: a window with choices in it, a check and a repair of what is installed, and a download half the size. The right-click menu has *Open with…* and *Properties*, which are Windows' own, and `Alt`+`Enter` opens the second. In the web app, what turns text into vectors for search can be chosen, and an adapter for a real model is written and has not been run with one. Removing it leaves Sift in the list of installed apps (above). Nobody had run its setup program by hand, or chosen either of the menu's new entries in a real window, when it was released. |
| Earlier still | **1.7.0.** In the web app: the server answers this machine and its own page and nobody else, where it used to answer anyone; a file keeps its tags when it is renamed or moved, by Sift or by anything else, and a lost database is rebuilt from the files; a rename leaves the file in its folder, where it used to move it to the top one; a link is no way out of the root; hidden files are hidden; the recycle area can be emptied; a cancelled or failed copy leaves no part of a file; the search badge says *fuzzy*; the database's schema number is acted on; `npm run seed` deletes nothing. CI runs the engine's tests, which it never had. And the documents say how to run it, back it up, and where it stops. In the native shell, an unused module is deleted and nothing a person can see is changed: the window it installs is 1.6.0's. Nothing it added to the page had been run in a browser when it was released, and the web app had been run on Linux only. |
| Before those | **1.6.0.** Dragging inside the window: onto a folder in the list, a place in the sidebar, a step of the address bar. Files dragged in from Explorer are copied into the folder on screen. *New folder* and *Paste* in the menu of every row. A setup program installs it. Nobody had dragged anything in a real window when it was released, and nothing can be dragged out of it. |
| The engine and the browser shell | Changed in 1.5.0 for the first time since 1.1.0, and again in 1.7.0, 1.8.0, 1.9.0 and 1.11.0. They run from source with Node 22. |

## What 1.11.0 has not had

A person running its setup program, or choosing *Open with…* or *Properties*
in a real window. The setup program is 1.8.0's, unchanged; CI has installed
with it and opened the dialog of the other, and nobody has done either by
hand.

Its web app: a person. Before 1.11.0 the web app was run on Windows, and
most of what 1.9.0 and 1.11.0 add to the page was driven in a browser there
by Claude, against a test folder; no person has used it yet, and the
browser checks are not committed (item 11 below). What 1.8.0 and 1.11.0 add
to search, a real sentence model, has not been run with its real weights,
and its threshold is a first guess until measured. *Optimize Drives* has not
been pressed in a test.

In its native shell, what 1.6.0 had not had: a person dragging anything. Of
the other file operations, one person has used copy, paste and delete, and
nobody has reported on the rest. Live refresh has not been seen in a real
window either: the watch ran in CI, and nobody has watched a folder change
and seen the listing move by itself.

1.3.0 is the first version that changes files, and it was released before any
person had used it. Tests stand behind it, on a real Windows machine, against
the real Recycle Bin and clipboard. One of them found Windows destroying a
file that every other test called safe ([NATIVE.md](docs/NATIVE.md), item 23).
Tests find what somebody thought to ask.

**What has happened since.** Its author installed 1.3.0, opened it, and sent
two pictures: a home folder, and the root of a drive. The address bar draws
the drive in both, which is ticked below. The status bar was counting things
it did not list, which is fixed in 1.4.0 ([NATIVE.md](docs/NATIVE.md), item
25). And no file operation was tried. What was expected is what File
Explorer offers, a right-click menu and drag and drop, and 1.3.0 has neither:
everything on the list below was behind a key. 1.4.0 has the menu
(NATIVE.md, item 26), and was released before anybody had seen it on a
screen. [What comes next](#next-in-order) begins with drag and drop.

Then he installed 1.4.0, and sent two more pictures: a home folder, and the
same folder with the menu open on one of its rows. The menu is drawn as it
was meant to be, at the pointer, with the row selected. The status bar counts
what is listed. Both are ticked below. No entry of the menu was chosen in
either picture. And the list in both fills the window, which is what 1.4.0's
menu had not allowed for: the folder's own menu opens on the empty part of
the list, and that folder has none. 1.6.0 has *New folder* and *Paste* in
the menu of every row (NATIVE.md, item 27).

After the pictures he said, in words, that clicking the menu's entries works,
and that copy, paste and delete work. That is the first report of a person
changing files with Sift, and it is ticked below as far as it goes. It does
not say which way the paste was made, and it does not mention rename, a new
folder, a move, or taking something back out of the Recycle Bin.

1.6.0 has dragging as well (NATIVE.md, item 28), and was released before
anybody had dragged anything in a real window.

On 2026-12-03 he sent another picture: the native shell running on his
Windows machine, Vulkan in the status bar with an RTX 5050 named beside
it, his home folder listed, and the status bar counting what is listed.
No file operation is shown in the picture, so nothing new is ticked below.

So the list stands, for whoever uses 1.6.0 or later, with dragging added to
it:

1. **Someone uses it on Windows, on files that do not matter.** What to try:
   - [x] a right-click on a row opens its menu at the pointer (seen once, on
         a folder, at 100% scale, on one machine)
   - [x] the menu's entries answer to a click, and copy, paste and delete
         work (said of 1.4.0 by its author, in words. Which way the paste was
         made is not said: 1.4.0 has it on `Ctrl`+`V`, in the palette, and in
         the menu of the empty part of a list)
   - [ ] *Rename* in that menu does what it says
   - [ ] *New folder* and *Paste into …* at the end of a row's menu work
   - [ ] a file dragged onto a folder in the list is moved into it: the
         folder lights up, and a label at the pointer says *Move … to …*
   - [ ] the same onto a place in the sidebar, and onto a step of the
         address bar
   - [ ] with `Ctrl` held it is a copy, and the label says so
   - [ ] held at the bottom of a list longer than the window, a drag scrolls it
   - [ ] `Esc` during a drag gives it up, and so does switching to another
         window with `Alt`+`Tab`: nothing is moved
   - [ ] dragging *Desktop* or *Pictures* is refused, and the label says why
   - [ ] **files dragged from Explorer onto the window are copied into the
         folder on screen.** This rests on the window toolkit and has been
         seen by nobody (NATIVE.md, item 28)
   - [x] the status bar counts what is listed (seen once, in a folder with
         hidden items left out)
   - [ ] `F2` renames, `Esc` gives up, and a name that is taken is refused
   - [ ] `Ctrl`+`Shift`+`N` makes a folder and lets it be named
   - [ ] what was deleted can be restored from the Recycle Bin
   - [ ] `Ctrl`+`C` then `Ctrl`+`V` in the same folder makes `name - Copy`
   - [ ] **`Ctrl`+`V` works at all with files on the clipboard.** This is the
         one most likely not to (NATIVE.md, item 22). *Paste* in the palette
         (`Ctrl`+`K`) is the same command if it does not
   - [ ] copy in Explorer and paste in Sift, and the other way round
   - [ ] `Ctrl`+`X` then `Ctrl`+`V` onto another drive moves everything and
         loses nothing
   - [ ] a large copy shows its progress, and **Stop** stops it
   - [x] the address bar shows `C:\` (seen in two folders, at 100% scale, on
         one machine)
   - [ ] in a narrow window the sizes are whole
2. **What that turns up is fixed**, in a release of its own.

## Next, in order

For the native shell. Each is its own piece of work, and the order is by what
a person using it would miss first. The first person to use it expected a
right-click menu and drag and drop before anything else: a file manager
is used with the mouse, and 1.3.0 could be asked to change a file only by
key. The menu came in 1.4.0, and dragging inside the window in 1.6.0.
The rest of drag and drop leads what is left.

1. **Dragging out of Sift**, onto the desktop or into Explorer. And a drop
   from Explorer that goes into the folder it was let go of over: today it
   goes into the folder on screen, because the window toolkit says which
   files arrived and not where. Both need Windows' own drag-and-drop
   interfaces, written by hand, and neither can be tested without a window.
2. **Windows' own folders, in every operation.** Desktop, Documents, Pictures
   and the like are known to Windows by where they are. A drag does not move
   them. Cut and paste still does, and so do rename and delete, as they have
   since 1.3.0. Explorer does all of these by telling Windows as well. Sift
   should do the same, or refuse.
3. **The rest of Explorer's entries in the right-click menu**: Send to, and
   what other programs add. *Open with…* and *Properties* are in 1.8.0,
   because Windows knows those two by name. The rest is the shell's
   `IContextMenu`, which is not written, and which cannot be tested without
   a window. With it: a menu on the sidebar and the address bar, and the
   Menu key. And a place for the folder's whole menu that is always on
   screen: in a list that fills the window, only *New folder*, *Paste* and
   *Properties* can be reached with the mouse.
4. **Undo for rename, copy and move.** A delete can be taken back from the
   Recycle Bin; nothing else can be taken back at all. The engine has an undo
   ledger and the native shell cannot reach it.
5. **Names in every script.** Names outside Latin, Greek and Cyrillic are
   drawn as empty boxes, because the toolkit draws text from the fonts it
   carries and those are the scripts they have. Windows' own text renderer
   would fall back to other fonts by itself; Sift does not draw through it.
   In two parts:
   - *Fallback fonts.* Read the fonts Windows already has (for Chinese,
     Japanese and Korean first) and give them to the toolkit as fallbacks. No
     new dependency. It costs memory, tens of megabytes a font, and a little
     time at start, both to be measured. It has waited for one reason: nobody
     can look at the result. CI cannot open the window, so the only check
     there can be is that a glyph exists for a character, not that a name
     reads right.
   - *Shaping and direction.* The toolkit lays out one character after
     another, left to right. Arabic, Hebrew and the Indic scripts need their
     letters joined, reordered or run the other way, and would get their
     glyphs from the first part and still be wrong. That needs either a
     shaping library, which is a new dependency and a decision, or the text
     drawn through Windows itself, which is a different renderer.
6. **The time a frame takes, measured on a real device.** The 8 ms target is
   not claimed for the native shell, because nothing measures the GPU's share.
7. **Replacing, merging and deleting outright, when asked for.** All three are
   left out on purpose. Each needs a question put to the person, in a dialog
   the shell does not have yet. This is also what would let Sift delete on a
   network place, and delete what is larger than the Recycle Bin.
8. **Progress for a delete**, and a way to stop one.
9. **A screen reader can read it.** The interface is drawn, not built from
    controls, and exposes nothing. This is not a small gap.
10. **Direct3D**, so that the window opens where there is no Vulkan or OpenGL:
    Windows' basic display driver, many virtual machines, some remote sessions.
11. **Code signing** for the setup program.
12. **Tags and colours changed from the native shell.** They are read-only
    there, from a snapshot the engine exports.
### For the engine and the browser shell

In order. 1.7.0 did five things that were on this list: tags follow their
file, hidden files are hidden, a link is shown as one and is no way out of
the root, the recycle area can be emptied, and a copy that fails removes what
it wrote. What they left undone is here with the rest.

1. **Another user of the machine cannot use the API.** **Released in
   1.11.0.** Every request to `/api/` needs Sift's token, kept in the
   data folder as `token` and printed in the start-up link; the link swaps it
   for an HttpOnly, SameSite=Strict cookie and leaves the address, and a script
   sends it as `X-Sift-Token`. And a lock, `sift.lock`: a second Sift on the
   same data is refused and names the first. A program running as the same
   person can still read the token file, as it can read their files.
2. **The engine run somewhere other than Linux.** On Windows, where tags go
   into NTFS streams and neither writing them nor reading them back has ever
   run; on macOS, where file names come back with their accents written the
   other way, and where the copy of a tag in the file cannot be written at
   all with what the system ships. In CI.
3. **A tagged file known by what it is**, and not only by where it is and
   what it carries. Today a record left behind by a file another program
   moved attaches to the next file made at that path, and a file moved by
   another program on a volume that holds no copy loses its tags. The file's
   identity in the row would close the first and most of the second. It is a
   change of schema, the first one.
4. **Tags read back without `python3`.** On Linux the pass over the tree is a
   `python3` process, because Node cannot read an extended attribute. And a
   pass that reads only what changed, where today it reads every file.
5. **A screen reader can use the list.** The roles of a grid, the selection
   and the position announced, and then tried with one. Contrast checked in
   both themes, and a style for Windows' high-contrast mode.
6. **The recycle area has a limit**, of size or of age, kept without being
   asked. **Released in 1.11.0**, and off unless set in
   Settings: what goes is gone for good. When set it is kept after every
   operation and every six hours, oldest deletions first, and written in the
   log; the deletions that went can no longer be undone, and undo says so.
   Not done: the system's trash as a choice.
7. **Windows' hidden attribute**, which the list does not read. And a link to
   a folder opened as a folder, where it leads inside the root.
8. **The root held against a link put in place during a request.** The check
   is made when the request arrives and the file is opened after.
9. **A real embedding model** in place of the feature-hashed one. **Released in
   1.11.0:** BAAI/bge-small-en-v1.5, quantized ONNX, on the
   CPU in the workers, from a model folder beside Sift that `npm run
   fetch-model` fills once, checked against pinned sums; onnxruntime-node and
   sqlite-vec as optional add-ons; a trigram index over names and paths fused
   into search as a third list ([SEARCH.md](docs/SEARCH.md)). What is left: a
   run with the real weights, and the floor measured from it. It reads English
   only; scripts other than Latin still want a multilingual model.
10. **An approximate index** for a million chunks, and the list looked at
    above half a million rows. sqlite-vec, when installed, answers in SQLite
    instead of a scan in JavaScript; it is exact, not approximate, and has not
    been measured at that size.
11. **The browser tests committed**, run in CI, and the pictures taken again.
    Nothing tests the page: the commands 1.7.0 added to it were checked by
    reading them and by the routes they call.
12. **Strings that can be translated.**

## Not known

Things that a decision above rests on and nobody has established.

- Whether `Ctrl`+`V` reaches Sift in a real window when the clipboard holds
  files. It rests on a reading of the toolkit's source.
- Whether a full Recycle Bin makes room by dropping what it has held longest.
  Sift assumes so, which is why what is deleted together must fit together.
- Why Windows gave no warning before running the unsigned setup program.
- What the setup program CrimsonInstall makes does when a person runs it. CI
  has run it; nobody has. Three things in particular: whether its window reads
  well; whether `Uninstall.exe` is deleted at a restart for somebody who is not
  an administrator, as Windows' documentation says it will not be; and whether
  a file named like a system DLL, put beside the setup program, is loaded by
  it.
- How the window looks at other display scales and on other graphics cards.
  Five pictures exist, of two folders on one machine.
- Whether a drag works in a real window. Nobody has done one.
- Whether the web app works on Windows or on macOS, in any browser but
  Chromium, or with a folder on a network share. The README's "Known
  unknowns" has the whole list.

## Rules the list has to keep

- The core uses the standard library only. Outside it there are three
  third-party crates: `eframe`, `egui`, `windows-sys`.
- `unsafe` stays in one module.
- Nothing in Sift contacts the network, and the web app's server answers
  this machine and its own page only.
- The web app has no dependencies.
- A release is made by CI from a tag, with its setup program, and never by hand.
- Changing files must cost little when it goes wrong: nothing replaced,
  nothing deleted outright, nothing removed that was not copied
  ([NATIVE.md](docs/NATIVE.md), rule 10).
