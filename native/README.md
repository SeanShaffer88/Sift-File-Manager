# The native shell

A second front end for Sift: a file manager window for Windows, written in Rust.
It browses the real file system without ever blocking the window on the disk,
renames, copies, moves and recycles what it lists, and lays the tags and folder
colours from the Sift engine over it.

```
cd native
cargo run --release -- [DIR]                      # the window; DIR defaults to your home folder
cargo run --release -- DIR --dump                 # list DIR on standard output, no window
cargo run --release -- DIR --profile FILE         # with tags and folder colours (see below)
cargo run --release -p sift-bench -- --check      # what a key press and a frame cost

cargo test --workspace                            # the adapters and the entry point
cd nodeps && cargo test                           # the application itself; needs nothing but std
```

Tags and colours live in the engine's database. `node tools/native-profile.mjs
--dir SOME/FOLDER --out FILE` exports them as a snapshot, and `--profile FILE`
loads it. The shell does not need the engine running, and does not need a
snapshot to browse.

A snapshot is a file made at one moment. The shell never opens the engine's
database and never talks to the engine, so what is tagged afterwards is not in
it until it is made again. **The installed shell is started without one**, so
the Sift in the Start menu shows no tags or colours at all.

## Installing it

Every release from 1.2.0 on has a setup program among its files, and 1.1.0 was
given one afterwards. Up to 1.7.0 it is `Sift-Setup-<version>-x64.exe`, built
in this repository. From 1.8.0 it is `Sift-v<version>-x64-Setup.exe`:
[CrimsonInstall](https://github.com/SeanShaffer88/CrimsonInstall) 0.8.1, an
installer by the same author, with Sift packed into it. **Its uninstaller has
a fault**: it removes Sift's files and leaves Sift in the list of installed
apps and in the Start menu
([NATIVE.md](../docs/NATIVE.md#the-setup-program) has that, and everything else
the change brought and gave up).

The latest release is 1.11.0, which changes the web app and nothing here:
the window it installs is 1.10.0's. 1.10.0 changed the native shell and
nothing else: the folder on screen is watched and read again by itself. 1.9.0
changed the web app and nothing here: the window it installs is 1.8.0's.
1.8.0 was the first with *Open with…* and *Properties* in
the right-click menu. 1.7.0 changed the web app and the documents: the
window it installs is 1.6.0's. 1.6.0 was the first in which files can be
dragged, and with *New folder* and *Paste* in the menu of every row. 1.5.0
changed the engine and the browser shell, and the native shell it installs
behaves as 1.4.0's does. 1.4.0 was the first with a right-click menu, and with
a status bar that counts what is listed. 1.3.0 was the first with file
operations ([Changing files](#changing-files), below) and with the fix to the
address bar; in it they are behind keys only. The Sift that 1.1.0 or 1.2.0
installs browses and opens files and changes nothing.

What 1.8.0's setup program puts on the machine, by default, for the person
running it and without administrator rights:

| | |
|---|---|
| Files | `sift.exe`, `LICENSE.txt`, `THIRD-PARTY-NOTICES.txt`, `install.json` and `Uninstall.exe`, in `%LOCALAPPDATA%\Programs\Sift` |
| Start menu | a folder, `Sift`, holding `Sift` and `Uninstall Sift` |
| Installed apps | an entry, `Sift`, under the current user's registry key |

Its window also offers an install for all users (which asks for administrator
rights), another folder, and a shortcut on the desktop. Run it again to update.
Remove Sift from Settings, Apps, Installed apps, or with *Uninstall Sift*.

- **After removing Sift, run the setup program with `--uninstall`**
  (`Sift-v1.8.0-x64-Setup.exe --uninstall`). The uninstaller of
  CrimsonInstall 0.8.1 leaves Sift in Installed apps and in the Start menu,
  and that removes it from both.
- **If an older Sift is installed, remove it first.** The setup programs of
  1.1.0 to 1.7.0 used the same folder, and the new one does not recognise what
  they left.
- **Close Sift before updating or removing it.** Neither works while it is open.
- **Removal empties the folder Sift was installed into.** `Uninstall.exe`
  itself stays until Windows restarts, or until you delete it.

Without a person: `--install --silent` installs, `--uninstall --silent`
removes, `--install --dry-run --json` prints every place that would be written
and writes nothing, `--verify` checks an install and `--repair` mends one.
`--help` has the rest. The exit code is 0 when it worked and 1 when it did not.

**It is not code-signed**, so Windows may say it does not know the publisher
and ask before running it: choose *More info*, then *Run anyway*. The one
person who has reported installing an earlier release saw no such warning.

**It is built for x64 only, and for Windows 10 or later.** There is no ARM64
setup program. Windows 11 on ARM runs x64 programs, and nobody has tried this
one there.

To make the setup program yourself, on Windows:
`pwsh .github/scripts/build-installer.ps1` leaves it in
`native\target\installer\`. That is the script CI runs. It downloads
CrimsonInstall, and runs it only if it is the file `native/crimsoninstall.json`
names.

## How it is put together

```
 native/nodeps/  standard library only,            native/  everything that needs more
                 `unsafe` forbidden
┌─────────────────────────────────────────┐      ┌──────────────────────────────────────────┐
│ sift-core    the application: state,     │◀─────│ sift-render-egui   Scene → egui shapes   │
│              commands, layout, and the   │      │                    egui input → core     │
│              driver that runs it         │◀─────│ sift-platform      Win32: the only crate │
│ sift-fs      std::fs behind a port, on   │      │                    with `unsafe`         │
│              worker threads              │◀─────│ sift-native        main.rs: the window   │
│ sift-resgen  writes the .res the linker  │      │ sift-bench         the cost harness      │
│              embeds (icon, manifest,     │      │                                          │
│              version)                    │      │                                          │
└─────────────────────────────────────────┘      └──────────────────────────────────────────┘
```

The inner workspace is the application. It has no file system, no clock, no
threads of its own and no window: input arrives as data, and what comes out is
data — a list of *effects* to perform and a *scene* to draw.

```
  input ──▶ App ──▶ effects ──▶ backends (worker threads) ──▶ events ──┐
             ▲  │                                                      │
             │  └──▶ layout ──▶ Scene + HitMap ──▶ a renderer          │
             └─────────────────────────────────────────────────────────┘
```

| Crate | What it owns | Depends on | Tests |
|---|---|---|---|
| `nodeps/core` | state and reducer, command registry, selection, text fields, layout, the scene vocabulary, the snapshot decoder, the driver; what a file operation is, and what a name may be | std | 288 on Linux, 292 on Windows |
| `nodeps/fs` | reading directories, and carrying out file operations; a thread per request | std, core | 58 on Linux, 52 on Windows |
| `nodeps/resgen` | the Windows `.res` format | std | 19 |
| `platform` | shell verbs, the clipboard (text, and lists of files), the Recycle Bin, a rename that replaces nothing, drives and known folders; the dialog; and the registry and the Start menu shortcut, which only the setup program built here used ([ROADMAP.md](../ROADMAP.md), at the top) | core, `windows-sys` | 15 on Linux, 65 on Windows |
| `render-egui` | drawing a scene, translating input, measuring text | core, `egui` | 56 |
| `.` (`sift-native`) | the command line, `--dump`, the window, and which backends it is given | core, fs, platform, render-egui, `eframe`; resgen to build | 14 |
| `bench` | the frame-cost harness | core, render-egui, `egui` | (it is the measurement) |

Counts are as of 1.8.0: 450 on Linux and 498 on
Windows, as CI ran them;
`cargo test` prints the current ones. Where the two platforms differ, it is
because some tests can only run on one — permission bits, symlinks and file
names that are not Unicode on one side; drive letters and shares, the hidden
attribute, the real shell, the clipboard, the Recycle Bin, the registry and
the dialogs on the other.

### What "standard library only" means, and how it is held

`native/nodeps` is its own workspace. CI builds and tests it with an **empty
cargo home and no network** (`CARGO_HOME=<empty dir> cargo test --offline
--locked`): there is no registry index and no cached crate to resolve from, so a
third-party dependency added to any of the four crates fails the build. Its
committed `Cargo.lock` lists four packages and names no registry.

### Third-party code

Three crates, and `.github/scripts/check-no-deps.ps1` fails the build if a
fourth appears without being added to its list:

| Crate | Used for | Used by |
|---|---|---|
| `eframe` | the window, the event loop and the GPU surface (wgpu; Vulkan or OpenGL on Windows, not Direct3D) | `sift-native` |
| `egui` | turning shapes into triangles, delivering input events, fonts | `render-egui`, `bench`, `sift-native` |
| `windows-sys` | declarations of the Win32 functions; no wrapper layer | `platform`, on Windows |

egui is used as a canvas and an event source and nothing else. None of its
widgets, layout or interaction handling is involved: every rectangle, line and
run of text on screen is placed by `sift-core`, and what a click means is decided
there too. That is why the whole interface can be driven and inspected in tests
with no window.

### `unsafe`

Forbidden by the compiler in every target of every crate — libraries, binaries,
tests and build scripts — with one exception: the module
`platform/src/win32.rs`, which holds every foreign call behind functions that
take and return ordinary Rust types. CI checks that the lint is still switched on
everywhere and that there is still exactly one exemption.

## What you can do in it

Everything goes through one table of commands (`nodeps/core/src/command.rs`). A
key, a button, a column header and the palette all name a command from that
table, so there is no second way for anything to behave.

| | |
|---|---|
| Move around | `Enter` open · `Backspace` or `Alt`+`↑` up · `Alt`+`←` / `→` back and forward · `F5` or `Ctrl`+`R` refresh |
| Go somewhere | `Ctrl`+`L` or `Alt`+`D` edit the address (paste works; `..`, a relative path, or a bare drive such as `D:` mean what they do in Explorer) · click a breadcrumb · click a place in the sidebar |
| Find | `Ctrl`+`F` filter this folder · type in the list to jump to a name |
| Select | arrows, `Home`, `End`, `PageUp`, `PageDown`; with `Shift` to extend · click, `Ctrl`+click, `Shift`+click · `Ctrl`+`A` all · `Ctrl`+`I` invert |
| Sort | click a column header, or pick a sort from the palette |
| Files | `Enter` opens with the default program · `Ctrl`+`Shift`+`E` shows the item in Explorer · `Ctrl`+`Shift`+`C` copies its path · `Alt`+`Enter` shows its Properties (1.8.0) |
| Change | `F2` rename · `Ctrl`+`Shift`+`N` new folder · `Del` to the Recycle Bin · `Ctrl`+`C` copy · `Ctrl`+`X` cut · `Ctrl`+`V` paste here · `Esc` or the **Stop** button stops a copy or a move |
| View | `Ctrl`+`H` hidden files · `Ctrl`+`K` or `Ctrl`+`Shift`+`P` command palette · `F12` diagnostics |
| Leave | `Esc` backs out one layer at a time · `Ctrl`+`Q` quits |

## Changing files

Since 1.3.0. Nobody had used these at a desktop when it was released, so
they are built to rules under which a mistake costs little.

**With the mouse**, since 1.4.0. Right-click a file or a
folder for *Open*, *Show in Explorer*, *Cut*, *Copy*, *Copy path*, *Rename*
and *Delete to the Recycle Bin*. Right-click the empty part of the list for
*New folder*, *Paste*, *Refresh*, *Select all*, *Show or hide hidden files*,
and the folder's own *Show in Explorer* and *Copy path*. Since 1.8.0 both
menus end with *Properties*, and a file's has *Open with…* under *Open*.
Those two are Windows' own: Sift asks, and Windows opens its dialog or its
list of programs. A list that fills
the window has no empty part, so since 1.6.0 the menu of a
row ends with *New folder* and *Paste into …*, which names the folder on
screen: Explorer's *Paste* on a folder pastes into that folder, and Sift's
pastes into the one on screen. A right-click on a
row that is not selected selects it, and one inside a selection is about all
of it, as in Explorer. Each entry is the command its key runs, with the key
beside it, and one that cannot be chosen now is greyed. While the menu is open
no key reaches the list under it, and if the rows under it change it closes.
1.3.0 has no menu: in it the keys and the command palette (`Ctrl`+`K`) are
the only way in.

**By dragging**, since 1.6.0. Press on a file or a folder,
carry it over a folder, and let go: it is moved there. The folder can be a
row of the list, a place in the sidebar, or a step of the address bar, and it
lights up when it would take what is carried. A label at the pointer says
what letting go would do: *Move 3 items to Documents*. Everything selected
goes together. Within a drive it is a move and onto another drive a copy, as
in Explorer; `Ctrl` makes it a copy and `Shift` a move. Held at the top or
the bottom of the list, a drag scrolls it. `Esc` gives it up, and so does
another mouse button or switching to another window. Files dragged from
Explorer onto the window are copied into the folder on screen.

- **A drag that ends within 150 ms of the press is taken for a slip**, and
  moves nothing. There is no undo, and a file dropped into the next row by a
  hand that moved during a click is not where anyone would look for it.
- **A drag does not move the folders Windows keeps track of**: Desktop,
  Documents, Downloads, Pictures, Music, Videos, the user's own folder,
  AppData and the like, or a folder that holds one. Windows has an entry
  saying where each is, and Sift would move the folder without changing it.
  With `Ctrl` they are copied. Cut and paste, rename and delete do not check
  this yet.
- **Files from Explorer are always copied, and always into the folder on
  screen**, wherever in the window they are let go of. Sift is told which
  files arrived and not where.

- **Nothing is replaced.** A taken name gets the next free one,
  `report (2).pdf`. A copy pasted beside its original is `report - Copy.pdf`.
  A rename onto a taken name is refused. There is no "replace" and no "merge":
  a folder copied to where one of its name already is arrives as `Photos (2)`.
- **Delete means the Recycle Bin and nothing else.** There is no way to delete
  outright. Sift first measures what it is asked to delete, a folder with
  everything in it, and goes ahead only if all of it fits in the Recycle Bin of
  its drive. Otherwise nothing is touched, and it says so. The reason is
  something Windows does: handed a file larger than the bin by a program that
  has told it not to ask questions, it deletes the file for good
  ([NATIVE.md](../docs/NATIVE.md), item 23). Where Sift cannot read the bin's
  size, which includes every network place, it does not delete at all.
- **A move never removes what it has not copied.** Between two drives a move
  is a copy first, and each original goes only once its copy is there and is
  the same size.
- **A name Windows would take for another is left alone.** Windows reads
  `report.` and `report ` (ending in a space) as `report`, and `NUL.txt` as a
  device. Sift lists such files and will not rename, copy, move or delete them.
- **One operation at a time.** A copy or a move shows how far it has got in
  the status bar and can be stopped: what was copied stays, and a half-written
  file is removed. A rename, a new folder and a delete cannot be stopped.
  Closing the window stops a copy or a move and waits up to three seconds for
  it to tidy up.

The clipboard is Explorer's, so what is copied or cut in one can be pasted in
the other. A copy keeps the contents, the modified time, read-only, the hidden
attribute and the mark Windows puts on a downloaded file. It does not keep the
created time, permissions (the copy takes those of the folder it lands in),
encryption, or any other alternate data stream. A link is copied as a link and
never followed.

Afterwards the folder is read again, what was made is selected, and the status
bar says what happened, with the first reason if something failed. The
diagnostics panel (`F12`) has every reason, with its full path.

## What is not there

In rough order of how soon someone would notice:

- **The window needs a graphics driver that offers Vulkan or OpenGL.** The
  driver that comes with a graphics card does. Windows' basic display driver,
  many virtual machines and some remote sessions do not, and there the window
  cannot open; Sift says so and stops. It does not draw through Direct3D, which
  would have worked on those machines.
- **File names outside Latin, Greek and Cyrillic are drawn as empty boxes.** The
  fonts bundled with egui have no glyphs for Chinese, Japanese, Korean, Hebrew,
  Arabic, Thai or Devanagari, and only some emoji (measured: none of the sample
  characters in those scripts, 1 of 3 emoji). The names are handled correctly —
  listed, sorted, opened — but not legible. The fix is to load the system's fonts
  as fallbacks, which needs no new dependency; right-to-left and shaped scripts
  would then have glyphs but still not be laid out properly, because egui does
  no text shaping.
- **No undo.** A delete can be taken back from the Recycle Bin. A rename, a
  copy or a move is taken back by hand, and Explorer's `Ctrl`+`Z` knows nothing
  of what Sift did.
- **No replacing, no merging, and no deleting outright**, on purpose, for now;
  and so no deleting on a network place, and none of anything larger than the
  Recycle Bin of its drive. See [Changing files](#changing-files).
- **A delete shows no progress and cannot be stopped.** Windows carries it out.
- **Nothing can be dragged out of the window**, onto the desktop or into
  Explorer. Before 1.6.0 nothing can be dragged at all; since then it can
  inside the window, and files can be dropped in from Explorer. The rest is
  first on
  the [roadmap](../ROADMAP.md).
- **The right-click menu has Sift's own commands, and two of Explorer's.**
  *Open with…* and *Properties* are in it since 1.8.0: Windows knows them by
  name, and is asked. The rest of Explorer's menu is not: Send to, and what
  other programs add. Those need the shell's `IContextMenu`, which is not
  written. There is no menu on the sidebar or the address bar, and neither
  the Menu key nor `Shift`+`F10` opens one.
- **In a folder that fills the window, most of the folder's own menu cannot
  be reached with the mouse.** It opens on the empty part of the list, and
  such a folder has none. Since 1.6.0 every row's menu has *New folder* and
  *Paste*; in 1.4.0 and 1.5.0 it does not. *Select all*, *Show or hide hidden files*,
  and the folder's own *Show in Explorer* and *Copy path* are behind their
  keys or the command palette there.
- **No screen-reader support.** The interface is drawn, not built from controls,
  and exposes no accessibility tree. This is not a small gap.
- **Live refresh is new in 1.10.0.** The folder on screen is re-read by
  itself when another program changes it, the way `F5` re-reads it. Its
  Windows watch ran in CI, and has not run in a real window.
- **Tags and colours are read-only, and only as fresh as the snapshot.** The
  installed shell has no snapshot, and so has neither.
- **A path longer than 260 characters** is listed, copied and renamed: the
  standard library asks Windows in the long form by itself, the rename that
  will not replace does the same, and a test renames at more than 300
  characters. What goes through the Windows shell was not tried at that
  length: the Recycle Bin, Open, Show in Explorer, files on the clipboard.
- **A link is shown as what it points at.** A linked folder opens like a
  folder, and nothing says it is a link. A copy copies the link. Junctions
  were not tried.
- **One layout, one window, one dark theme.** No dual pane, columns or tree; no
  tabs; no light theme or high-contrast mode.
- **No thumbnails or search.**
- **The address bar does not expand `~` or `%VARIABLES%`**, and a folder you
  reach by typing keeps the capitalisation you typed.

## What has and has not been verified

Be clear about which is which.

**Run and tested here, on Linux, headlessly.** The application core; the
file-system workers against a real disk (including unreadable folders, broken
links, names that are not Unicode, and ten thousand entries); the egui adapter
against a real `egui::Context` and its real fonts; the command line and `--dump`;
the cost harness; and the path from the engine's database through the snapshot to
a tagged row (`test/native-e2e.test.mjs`).

**Compiled for Windows here, but run only by CI.** Everything in
`platform/src/win32.rs`, and the tests of what an address with a drive or a
share in it means, which have no meaning on Linux. CI runs the calls that cannot
put a window on an unattended machine: errors for missing and malformed paths, a
clipboard round trip, the list of places. Opening a real file and revealing one
in Explorer are **not** exercised anywhere, because both open windows.

**File operations: run by CI on the real thing, and used by nobody when 1.3.0
was released.** The executor
and the backend that runs it are tested on Linux and on Windows against real
scratch folders. On the Windows machine the tests go where a stand-in could
not: files and folders are sent to the real Recycle Bin and counted there; a
file another program holds open is refused and named; lists of files go
through the real clipboard, copied and cut; a rename refuses to replace; and
from the command to the disk a folder is made, renamed, copied, moved between
two drives and recycled. One test changes the Recycle Bin's settings for a
drive, on a build machine only, and puts them back: with the bin switched off,
or smaller than a file, a folder, or two files together, nothing is deleted.
That test is how it was learned that Windows destroys what does not fit
([NATIVE.md](../docs/NATIVE.md), item 23). **None of it has been used by a
person**, and `Ctrl`+`V` in particular rests on a reading of the toolkit's
source (item 22). These tests use the clipboard and the Recycle Bin of whoever
runs them: afterwards the clipboard has changed, and there are a few small
files named `sift-…` in the bin.

**The right-click menu: tested from the click to the request, and seen
once.** What a right-click selects, what each entry asks for, that no key
reaches the list under an open menu, that a greyed entry does nothing, that a
folder arriving under an open menu closes it, and that the menu is whole
inside the narrowest window: each is a test in the core, and one more goes
through the window toolkit's own input. Five were checked by breaking the
code they guard. How it looks was checked in pictures drawn from the layout
with the real fonts. Then its author sent a picture of 1.4.0 with the menu
open on a row, and it is drawn as it was meant to be. The same picture showed
what no test had asked about: a list that fills the window has no empty part,
so the folder's own menu could not be reached in it
([NATIVE.md](../docs/NATIVE.md), item 27). He has since said that clicking
its entries works, and that copy, paste and delete work.

**Dragging: tested from the press to the request, and done by nobody.** When
a press is still a click, what is carried, each place it can and cannot be
put down, each way of giving it up, the list scrolling under it, and files
arriving from another program: 32 tests in the core, and 7 more through the
window toolkit's own input. 13 were checked by breaking the code they guard.
The label and the lit folder were looked at in pictures drawn from the layout
with the real fonts. **Nobody has dragged anything in a real window**, and
that the toolkit hands over files dropped from Explorer was read in its
source and not seen.

**Not compiled here at all.** The window itself: `eframe`, the event loop and
the GPU. `src/main.rs` is type-checked locally against a stand-in with the same
signatures; the real thing is built only by CI. CI cannot open it either: the
runner's graphics driver offers neither Vulkan nor OpenGL.

**The setup program: run by CI, on a real Windows machine, by a script.** On
every push the Windows job installs Sift with it, compares every installed file
byte for byte with what went in, reads back the registry values and the
shortcut, installs again to see that nothing is rewritten, tries to update and
to remove while the program is held open, updates, and removes; then does it
once more through the dialogs, read and answered through the interface a screen
reader uses. What installing means is also tested on Linux, against a machine
made of temporary folders. **One person has run it:** its author installed
Sift with it at a Windows desktop, and says Windows gave no warning first.
Nothing else about that run has been reported.

**Seen three times.** How it looks. There is no display where it was written, and for
two releases nobody had seen the window. The day 1.2.0 was released, its author
installed it at a Windows desktop, opened it, and sent a screenshot: a home
folder listed, drawn through Vulkan on an NVIDIA graphics card at 100% scale,
and laid out as the layout says it should be, except that the drive was missing
from the address bar. That was a rounding error every test had passed over. It
is in 1.1.0 and 1.2.0, and fixed in 1.3.0 ([NATIVE.md](../docs/NATIVE.md),
item 19). The day 1.3.0 was released its author sent two more pictures, of a
home folder and the root of a drive. The drive is drawn in both. The status
bar was counting what it did not list, which is fixed in 1.4.0 (item 25).
Of 1.4.0 he sent two more, of the home folder with the right-click menu open
and without. The menu and the new status line are as they were meant to be,
and the list fills the window (item 27).
Five pictures of two folders on one machine is all that is. In words he has
added that the menu's entries work, and that copy, paste and delete work.
Nothing else in use has been reported on: no key, no opened file, no rename,
no drag, no other display scale. The layout is
otherwise tested as geometry — what is drawn, where, and in which colour role —
not as pixels, so treat the visual design as barely proven. The GPU's share of
a frame is not measured at all; the harness cannot see it.

The toolchain used locally was an unofficial repackaging of Rust 1.100.1, run in
a sandbox with no network and no access to this repository. Its results are a
development aid. **CI, on GitHub's runners with the official toolchain, is the
compiler of record**; the log of each run is pushed to the `ci-log-windows` and
`ci-log-linux` refs.

See [../docs/NATIVE.md](../docs/NATIVE.md) for the reasoning, the measurements,
and what was found along the way.
