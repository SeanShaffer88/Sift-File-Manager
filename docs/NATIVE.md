# The native shell

**Version:** 1.11.0, the latest release. The native shell in it is 1.10.0's, unchanged; 1.10.0 watched the folder on screen and read it again by itself (item 31). Inside release 1.1.0 the native shell called itself 0.2.0; since 1.2.0
everything in the repository carries one number.
**Scope:** a second front end for Sift — a Windows file manager window in Rust —
that browses the real file system, changes it (rename, new folder, delete to
the Recycle Bin, copy and move, since 1.3.0), and shows the
engine's tags and folder colours; and the way it is installed: by a setup
program of its own from 1.2.0 to 1.7.0, and since then by CrimsonInstall with
Sift packed into it.

[native/README.md](../native/README.md) says how to run it and what is in each
crate. This document is the reasoning: the rules it is built on, how each claim
is checked, what the numbers are and are not, and what was found along the way.

## What changed since the first slice

The first slice (0.1) drew a listing that the engine had exported to a file. It
could not open a folder: there was nothing behind the picture. It also drew nine
characters that the font it used does not contain, so its icons and arrows were
empty boxes, and nobody could have known without a display.

0.2 is a different program with the same name:

| | 0.1 | 0.2 |
|---|---|---|
| What it lists | a snapshot the engine wrote | the real file system, read on worker threads |
| The interface | egui widgets | drawn by Sift's own layout; egui is the canvas |
| Where the logic lives | in the window code | in a core with no window, no disk and no dependencies |
| What a test can reach | decoding and formatting | every key, click and frame |
| Interactions | a few sort shortcuts | 33 commands in one registry, with a palette |
| Disk and shell work | on the window's thread | never on the window's thread |
| `unsafe` | a convention | a compile error outside one file |
| Rust tests | 38 | 244 on Linux, 256 on Windows |

1.2.0 leaves the shell as it was and adds the way it arrives: a setup program,
and releases that CI makes with the setup program in them. With its crates the
count was 319 on Linux and 344 on Windows.

1.2.1 was the number `main` carried next. It was one fix, to the first thing a
person saw when one finally looked (item 19), and the tests that would have
seen it: 326 on Linux, 351 on Windows. It was not released, on purpose: one fix
is not a release.

1.3.0 is the release that followed, with that fix in it. It adds
file operations: rename, new folder, delete to the Recycle Bin, copy and move,
with the rules they keep (rule 10) and what running them on Windows for the
first time turned up (items 20 to 24). The registry has 40 commands. The count
is 443 on Linux and 486 on Windows. It was released before any person had used
a file operation, and [ROADMAP.md](../ROADMAP.md) begins with that.

1.4.0 is the release after that. It is what came of the
author of Sift opening 1.3.0 and sending two pictures of it: the status bar
counts what is listed (item 25), and there is a right-click menu (item 26).
The registry still has 40 commands, because the menu adds none. The count is
472 on Linux and 515 on Windows. It was released before any person had seen
the menu on a screen.

1.5.0 is the release after that. Nearly all of it is in the engine and the
browser shell ([ARCHITECTURE.md](ARCHITECTURE.md), section 8). To the native
shell it added one module in the core, `dnd.rs`: a drag-and-drop state
machine with 13 tests, which nothing calls. The window it installs behaves
as 1.4.0's does. The count is 485 on Linux and 528 on Windows.

1.6.0 is the release after that. It has
dragging inside the window, and files dragged in from another program are
copied into the folder on screen (item 28). It also has what the author of
Sift found by opening 1.4.0 and sending two pictures of it: New folder and
Paste are in the menu of every row, because a list that fills the window has
no empty part to right-click (item 27). The registry still has 40 commands:
a drag asks for the move or the copy that paste already asks for. The count
is 529 on Linux and 574 on Windows. It was released before any person had
dragged anything in a real window.

1.7.0 is the release after that. It changes the web app and
the documents. In the native shell it deletes `dnd.rs`, the module 1.5.0 added
and nothing called, and its 13 tests with it. Nothing a person can see is
different. The count is 516 on Linux and 561 on Windows.

1.8.0 is the release after that. The setup program is no
longer built here: it is CrimsonInstall 0.8.1 with `sift.exe` packed into it
([The setup program](#the-setup-program), and item 29). The two crates that
were Sift's own setup program are deleted, with their 69 tests. The
right-click menu has two of Explorer's entries, *Open with…* and *Properties*
(item 30), which makes 42 commands in the registry. The count is 450 on Linux
and 498 on Windows.

1.9.0 is the release after that. It changes the web app —
navigation, the previewer, the Text Lab, the terminal, themes and the
environment inspector — and nothing here: the window it installs, and the
setup program that installs it, are 1.8.0's.

1.10.0 is the release after that. It changes the native
shell and nothing else: the folder on screen is watched and read again
when another program changes it (item 31), and `sift-platform` no longer
carries the registry writers, the shortcut maker and the user-folder finder
that only the old setup program called.

1.11.0 is the release after that, and the latest. It changes the web app
and nothing here: the window it installs is 1.10.0's.

## The rules it is built on

1. **The application is a function of its input.** `sift-core` has no file
   system, no clock, no threads and no window. Keys, clicks, the time and finished
   work arrive as data; effects to perform and a scene to draw leave as data. So
   a test can press `Ctrl`+`F`, type, and ask what colour the third row is.
2. **Nothing that can wait runs on the window's thread.** Listing a folder,
   sorting a large one, opening a file and touching the clipboard all happen on
   short-lived worker threads. A request that hangs — a network share that has
   stopped answering — occupies only itself; the next one gets a fresh thread.
3. **Every failure has a type and an answer.** A folder that cannot be read is
   `NotFound`, `AccessDenied`, `NotADirectory`, and so on, not a string. A worker
   that panics is caught and reported as an error. Stuck threads are counted, and
   past sixteen a new request is refused with a reason instead of joining the
   pile. Whatever happens, each request is answered exactly once.
4. **One way to do anything.** Every key, button, column header and palette entry
   names a command from one table. Nothing *does* anything directly, so two
   routes to the same action cannot drift apart.
5. **No formatting on the paint path.** Every string a row shows is built once,
   when the listing arrives. A frame lays out only the rows on screen.
6. **Strict decoding.** A snapshot that is truncated, has trailing bytes or an
   unknown version is rejected with the section and offset, not partly applied.
7. **`unsafe` in one file, enforced by the compiler.** See below.
8. **Write it ourselves unless there is a reason not to.** The resource table —
   icon, manifest, version — is written by `resgen`, in this repository. The
   reason is practical: `rc.exe` needs the Windows SDK, so a step that used it
   could never run on the Linux job, and what cannot run in CI quietly stops
   working.
9. **A number states what it was computed from.** No percentile is reported from
   fewer than 200 samples; below that, the code prints the sample count and what
   it would need. Figures from a handful of runs are printed as a range.
10. **Changing files costs little when it goes wrong.** Nobody had used a file
    operation when these were written, so they are built for the case that one
    of them is mistaken.
    - *Nothing is replaced.* Files are made with `create_new` and folders with
      `create_dir`, and a move goes through a rename that refuses to replace.
      A taken name means the next name, never the old contents gone.
    - *Nothing is deleted outright.* Delete is the Recycle Bin. An item
      Windows would not put there is left where it is, and named.
    - *Nothing is removed that was not copied.* A move to another drive is a
      copy, and each original goes only once its copy is there at the same
      size.
    - *Nothing is done to a name that means another.* Windows takes `report.`
      for `report` and `NUL.txt` for a device, so such a name is listed and
      otherwise refused.
    - *One operation at a time.* What it says when it ends is the whole of it
      when everything went, and the first reason when something did not.

## How each boundary is held

A rule nobody checks is a preference. These are checked on every push.

**No third-party code in the core.** `native/nodeps` is a separate workspace.
CI runs `cargo test --offline --locked` there with `CARGO_HOME` pointing at an
empty directory. With no registry index and no cached crate, there is nothing a
third-party dependency could be resolved from, so adding one fails the build
rather than passing review. Its committed lockfile lists four packages and no
source.

**Three third-party crates outside it.** `eframe`, `egui` and `windows-sys`.
`check-no-deps.ps1` reads every manifest and fails if a fourth is declared
without being added to its list — which makes adding a dependency something a
person has to write down.

**`unsafe` in one module.** The `unsafe_code` lint is `forbid` for every target
of every crate, set in the manifests so that tests, binaries and build scripts
are covered as well as libraries. The platform crate sets `deny` instead, with a
single `#[allow]` on `mod win32`. The check script does not search for the word
"unsafe" — the compiler already rejects the real thing and is not fooled by
comments. It checks what the compiler cannot notice: that the lint is still on
in every manifest, and that there is still exactly one exemption, in the
expected place. Injecting an `unsafe` block into the bench binary, an adapter's
test, the build script and the platform crate outside `win32` fails to compile
in each case.

**The executable really carries its resources.** The build script turns a
resource failure into a warning so the program still builds. That makes a green
build compatible with an `.exe` that has no icon, so `check-pe-resources.ps1`
reads the finished executable and checks the icon group against the `.ico`. It
also asks Windows to read the version back, because a version block can be in
the file and unreadable (item 15).

**Nothing to install first.** `check-pe-imports.ps1` reads the import table of
`sift.exe` and fails if it names a C runtime DLL. The setup program is held to
less, because it is not built here: it may name the C runtime that Windows has
carried since 10, and does, and what it names is written into the log. The
setup program Sift built for itself also carried the mark that makes Windows
load its DLLs from the system folder only, since a setup program is run from a
downloads folder that anything may have written to. CrimsonInstall's does not
(item 29).

**One version number.** `tools/set-version.mjs` writes it to the six places
that hold it; `test/version.test.mjs` fails if they disagree, or if the version
has no notes in `docs/releases/`.

**A release has its setup program.** Releases are published by the workflow,
as the last job of a run in which the setup program was packed and Sift was
installed with it, and not while the setup program has a fault that is listed
as blocking one. See below.

## How it is verified

There are three sources of evidence, and they are not equally strong.

**CI is the compiler of record.** `.github/workflows/native.yml` runs on
`windows-latest` and `ubuntu-latest` with the official toolchain: the std-only
workspace with nothing to resolve from; clippy with warnings as errors on both
workspaces; every test; the real binary listing a real folder; the path from the
engine's database to a tagged row; and the cost harness. The Windows job also
makes the release build, reads the finished `sift.exe` for its resources, runs
the boundary checks, packs the setup program, and installs, updates, repairs
and removes Sift with it on the runner. Each job pushes its log to a `ci-log-<os>` ref,
because GitHub's log API is unreachable from where this was written and a red
mark with no text is not a feedback loop. A picture of the setup program's
window travels on the same ref.

**A local toolchain, treated as untrusted.** crates.io and the official Rust
distribution are unreachable from the development sandbox. What was reachable
was an unofficial repackaging of Rust 1.100.1 on PyPI: its reported commit
matches the upstream release tag, but nothing vouches for it cryptographically.
It was run inside a jail — no network, no credentials, the repository invisible,
sources copied in and nothing copied out. The sources of egui and windows-sys
were fetched from their GitHub tags so the adapters could be compiled against
the real thing. `eframe` could not be (it brings winit, wgpu and some three
hundred crates), so `main.rs` was type-checked against a stand-in with the same
signatures and no window behind it.

What that buys is fast, honest feedback on everything that does not need a
window or Windows. What it does not buy is the last word on anything: every
claim below about Windows, clippy or the real window comes from CI.

| | Checked locally | Checked by CI |
|---|---|---|
| Core, file-system workers, resource writer | run | run, with an empty cargo home |
| egui adapter | run against real egui | run |
| Win32 module | type-checked for Windows | run on Windows |
| Addresses with drives and shares (`D:`, `\\server\share`) | type-checked for Windows | run on Windows |
| The window (`eframe`) | type-checked against a stand-in | built and linked; it cannot open on the runner (item 16) |
| The dialogs | type-checked for Windows | run on Windows |
| The folder watch | its gathering and answering run, against a watch that is faked; the Windows wait is type-checked | run, against a watch that is faked |
| The setup program, start to finish | packed, installed and removed by a CrimsonInstall built for Linux, which has no registry and no shortcuts | run on Windows: packed, installed, updated, refused a step back, repaired, removed, and all of it again over a Sift that 1.7.0's setup program installed |
| The scripts CI runs (PowerShell) | parsed for syntax only | run |
| clippy | not available | run, warnings are errors |
| Opening a file, revealing one in Explorer | — | not run: both open windows |
| Properties, and Open with | type-checked for Windows | Properties is run on Windows: the dialog is opened, seen after the thread that asked for it has ended, and closed. Open with is not run: its window belongs to another program |
| File operations: the executor and the backend that runs it | run, against real scratch folders | run, on both systems |
| The Recycle Bin, files on the clipboard, a rename that replaces nothing | type-checked for Windows | run on Windows, against the real ones |
| A file operation from the command to the disk (`native/tests/end_to_end.rs`) | run; the clipboard and the bin exist only on Windows, and their refusal is what is checked | run on Windows with the real clipboard and bin, and a move between two drives |
| `Ctrl`+`V` with files on the clipboard (item 22) | tested against events as egui-winit's source says they arrive | the same; no key has been pressed in a window |
| A file operation used by a person | — | — |
| How it looks | pictures drawn from the layout with the real fonts (item 21) | — |

**One desktop, three times.** For two releases nobody had seen the window: there is no
display where this is written, and the CI runner cannot open it. The day 1.2.0
was released, its author installed it at a Windows desktop with the setup
program, opened it, and sent a screenshot. It shows a home folder listed, the places and the drives in the sidebar, hidden items left
out and counted in the status bar, all drawn through Vulkan on an NVIDIA
graphics card at 100% scale, and laid out as the layout says it should be,
with one exception: the drive was missing from the address bar. Every test had
passed over that (item 19).

The day 1.3.0 was released he opened that as well, and sent two pictures: a
home folder, and the root of a drive. The drive is drawn in the address bar in
both, as the first step of a path and on its own, so the fix has now been
seen. The status bar was counting what it did not list (item 25). And no file
operation was tried: what he expected was a right-click menu and drag and
drop, as File Explorer has them, and Sift had neither.

He opened 1.4.0 too, and sent two more: the home folder again, and the same
with the right-click menu open on a row. They are the first sight of the menu
and of the status bar that counts what is listed, and both are as they were
meant to be. They are also of a list that fills the window, in which the
folder's own menu could not be reached (item 27). No entry of the menu was
chosen in either.

After them he said, in words, that clicking the menu's entries works, and
that copy, paste and delete work. That is the first report of a person
changing files with Sift.

That is the weakest of the three sources and the only one that has looked. It
is five pictures and one sentence: one machine, one graphics card, one
display scale, two folders, nothing in motion. Getting from the first folder
to the second took a click or a key, and it worked, and so did one
right-click. Of the file operations, copy, paste and delete are said to
work. Which way the paste was made is not said, and rename, a new folder, a
move, and the way back out of the Recycle Bin have not been reported on.
Nobody has dragged anything. Of the setup program that was built here, the
same person has said two things: that he installed Sift with it, and that
Windows gave no warning first. These documents had said that Windows would
warn. Nothing else about that run has been reported: not how the dialogs read,
nor updating, nor removing. The setup program that CrimsonInstall makes has
been run by CI and by nobody else.

**Tests that were made to fail.** A test that cannot fail proves nothing, so
several were checked by breaking the code they guard and confirming they notice:

| Deliberate break | What caught it |
|---|---|
| Selection's range of interest not widened downwards | a randomised consistency test and an existing reorder test |
| Selection clears every row and counts them twice on each key again | `sift-bench --check`, exit 1: 0.0013 ms against 0.0876 ms |
| Every frame visits every row | `sift-bench --check`, exit 1, on all three kinds of frame |
| Every idle run at 100,000 entries made 0.16 ms slower | `sift-bench --check`, exit 1 |
| Only one of those three runs made slower, or two | passes, and prints that the runs did not agree — which is the intent |
| Selection clears every row on each key, without the counting | **nothing**: 2 µs is under the check's allowance (see Measured) |
| The repaint compensation removed (below) | two adapter tests, one of them counting frames per caret blink |
| The shell spells lookup paths differently from the engine | the database-to-row test: `Drafts` instead of `Drafts  #Urgent  (coloured)` |
| The icon writer stores the width in both size bytes | the group-icon test, once it had a non-square image |
| `unsafe` added outside the Win32 module | the compiler, in seven places |
| A typed address, the start folder, or a sidebar place kept as written | an application test for each, through the address bar and the sidebar |
| A path whose text hides a doubled separator left alone | the tag test: one tag shown where there are three |
| A crumb with room fitted to its own width less padding again (item 19) | the core's address-bar test under a font of uneven widths; and the adapter's, with the real fonts: 25 of 130 drive roots drawn blank, `C:\` at 100% among them, and `Desktop` drawn `Deskt…` |
| No crumb fitted at all, even one the bar cuts short | the test that a long name is shortened inside its region |
| A crumb's label drawn 12 px further right, across the edge of its region | the adapter's three address-bar tests: the label is there, and its ink leaves its region |
| A delete handed to Windows with nothing measured first, as the code first was (item 23) | the settings test, on the build machine: with the bin at 1 MB, a file of 3 MB was destroyed |
| Every column given back its plain share of the row (item 20) | the adapter's narrow-window test: 271 of 675 cells cut into, at every width tried from 420 to 760 |

## The setup program

From 1.2.0 to 1.7.0 the setup program was Sift's own: three crates, no
installer toolkit, `Sift-Setup-<version>-x64.exe`. Since 1.8.0 it is
[CrimsonInstall](https://github.com/SeanShaffer88/CrimsonInstall), an installer
by the same author for his own programs, with Sift packed into it:
`Sift-v<version>-x64-Setup.exe`. Nothing of it is compiled here.

| File | What it is |
|---|---|
| `native/installer.toml` | what Sift is, as CrimsonInstall reads it: the name, the program to start, where it goes by default, which boxes the window shows |
| `native/crimsoninstall.json` | which CrimsonInstall: CrimsonInstall 0.8.1, by the address of its release, its size and its SHA-256; and the faults of it that are known; and which PortableApps.com Installer builds the portable form, pinned the same way |
| `.github/scripts/build-installer.ps1` | downloads that file, runs it only if it is that file, and has it pack `sift.exe`, the licence and the notices into a copy of itself |
| `.github/scripts/build-paf.ps1` | the portable form: takes the PortableApps.com Installer (also pinned in `native/crimsoninstall.json`, by size and SHA-256) out of its package and has CrimsonInstall's `paf-tree` build `SiftPortable_<version>.paf.exe` from the same payload |
| `.github/scripts/check-installer.ps1` | installs with the result, on the runner |

**What it does.** By default it installs for the person running it, without
administrator rights, into `%LOCALAPPDATA%\Programs\Sift`, the folder every
release has used: the program, its licence, the licences of what it is built
from, `install.json` (what was installed, for the uninstaller to read) and
`Uninstall.exe`. It adds a folder to the Start menu holding *Sift* and
*Uninstall Sift*, and an entry in Windows' list of installed apps. Its window
also offers an install for all users, which asks for administrator rights;
another folder; and a shortcut on the desktop. Run again, it updates. It
refuses to go back to an older version unless told to (`--force`). `--verify`
compares an install with what was installed, and `--repair` puts back what is
missing or changed. Everything the window does has an option on the command
line (`--help`). It needs Windows 10 or later, and says so on anything older.

**What was given up.** The setup program built here did four things this one
does not, and each was a rule with a test:

- *It updated and removed Sift while Sift was running*, or refused, said that
  Sift was running, and changed nothing. This one writes over the program,
  which Windows does not allow for a program that is running. An update then
  fails with Windows' own sentence about a file in use, having already
  replaced the licence. The program and the entry in installed apps are still
  the old ones, and `--repair`, or the update run again, puts it right. A
  removal says it succeeded and leaves `sift.exe`. **Close Sift first.**
- *It deleted nothing it had not put there.* This one empties the folder it
  installed into. In `%LOCALAPPDATA%\Programs\Sift` that is the same thing.
  In a folder you chose, it is everything in that folder.
- *It removed itself.* `Uninstall.exe` cannot delete itself while it runs. It
  asks Windows to delete it at the next restart, and until then the folder
  holds that one file. Windows' documentation says it grants that request to
  an administrator only; CI ran as one, and the request was granted. For
  anyone else the file would stay until it is deleted by hand, which has not
  been tried here.
- *It told Windows to load its DLLs from the system folder only*, because a
  setup program is started from the downloads folder. This one does not, and
  names `dwmapi.dll`, which is not one of the DLLs Windows always takes from
  its own folder. Whether a file of that name put beside the setup program
  would be loaded by it has not been tried here.

What was gained: a window with choices in it, where the old one asked one
question; `--verify` and `--repair`; a download less than half the size (5.7 MB
where 1.7.0's is 11.8 MB), because what is packed is compressed; and one
installer for all of its author's programs, with nothing of it to keep up here.

**A fault it was released with.** The `Uninstall.exe` of CrimsonInstall 0.8.0
and 0.8.1 removes Sift's files and leaves Sift in the list of installed apps
and its folder in the Start menu, both pointing at files that are gone
(`uninstaller-forgets-its-name` in `native/crimsoninstall.json`; item 29 has
why). The setup program itself, run with `--uninstall`, removes everything,
and that is how to finish a removal: `Sift-v1.8.0-x64-Setup.exe --uninstall`.
The fault is CrimsonInstall's to fix.

A fault can be listed as one that stops a release, and `publish-release.sh`
publishes nothing while one is. This one was listed so. 1.8.0 was released
with it all the same: its author was told what it does and asked for the
release, so it is listed as known, and the release's notes say what it does.
`check-installer.ps1` still expects it on every run, and fails when it is
gone, so that the list cannot go stale.

**On a machine that has an older Sift.** 1.1.0 to 1.7.0 used the same folder
and the same entry in installed apps, and their setup program left no
`install.json`. So this one takes the folder for somebody else's. In its
window that is a question; without the window it refuses unless told
`--force`. Told to, it installs, and Sift works. Three things of the old
install are left behind: its shortcut at the top of the Start menu, which still
starts Sift, and outlives a removal; a figure for how much space Sift takes,
which is the old one's; and a command for removing Sift without a question,
which names an option the new uninstaller does not have, and fails. **Remove
the older Sift first**, from Settings, and none of that happens.

**What CI does with it, on every push.** The Windows job builds the program,
writes the notices, packs the setup program, and reads it back three ways
before anything is installed with it: by CrimsonInstall's `inspect`, by
unpacking it and comparing what comes out with what went in, byte for byte,
and by asking Windows what the file says it is. Then it uses it on the runner,
which is a real Windows machine with a real registry:

- a dry run, which must name the folder, the files, the two shortcuts and the
  one registry key, and write nothing;
- an install without the window, after which every file is compared byte for
  byte with what went in, every registry value is read back, both shortcuts
  are resolved by the shell, `install.json` is read, and `--verify` is run;
- the same install again, which must change nothing;
- an update while the program is held open, and a removal while it is. What
  happens is written down (it is what the list above says), and one thing is
  required: the program on the machine is still whole;
- an update to a made-up later version, a step back that must be refused, and
  the step back with `--force`;
- an install damaged on purpose, which `--verify` must find and `--repair`
  put right;
- removal by the command Windows itself would run from Installed apps;
- all of that again over a Sift installed by the setup program of 1.7.0,
  which is downloaded from its release and held to its SHA-256;
- and the window, opened as a person would open it: its title, what a screen
  reader would be told it says, and a picture of it, saved beside the log.

**How a release is made.** Pushing a tag `vX.Y.Z` runs the whole workflow. The
last job needs every other job, checks that the tag is the version in
`package.json`, creates the release as a draft from `docs/releases/X.Y.Z.md`
with the setup program, the portable installer (`SiftPortable_<version>.paf.exe`,
a PortableApps.com Format installer of the same payload, made in the same run)
and `SHA256SUMS.txt` attached, checks what GitHub now
holds against what was built, and only then publishes it. That is the only way a release is made
here: nothing is attached by hand, so there is no step to forget. (GitHub will
still let anyone with the rights publish a release by hand. Nothing in a
repository can prevent that.) A release published before any of this existed
gets a setup program by running the workflow by hand with `installer_for` set
to its tag: that builds the earlier release's own program and packs it the
current way. 1.1.0 got its setup program that way, when the setup program was
still built here. 1.0.0 has no
native program to wrap. `docs/releases/` also holds the notes for the version
`main` carries, before there is a release for them to go on.

**Third-party notices.** `tools/third-party-notices.mjs` asks cargo which
packages it compiled for the release build and writes each one's licence, as
its authors published it, into `THIRD-PARTY-NOTICES.txt`; the standard library
is credited from the toolchain. A package published without a licence text
stops the build until someone has fetched the text and recorded where from, in
`native/notices/` (item 18). The file is about `sift.exe`. Of the setup
program, and the `Uninstall.exe` beside `sift.exe`, it says what they are:
CrimsonInstall, by the same author and under the same licence, whose release
does not list what it was built from. Its source says `windows-sys` and the
Rust standard library, which the file has already, and the GNU tools for
Windows, whose runtime's notice the file does not have.

**What it does not have.** It is not code-signed; that needs a certificate
this project does not have. So Windows may warn before running it. It shows
that warning for a file it has marked as downloaded, while its reputation check
is switched on. The one person who ran the setup program that was built here
saw no warning, and why not has not been looked into. The one CrimsonInstall
makes has not been run by a person.

## Measured

`sift-bench` drives the real application objects — the driver, the egui adapter,
a real `egui::Context` with its real fonts — over listings of 1,000, 10,000 and
100,000 entries, and times three things in each:

- **a key press**: handling one cursor key, with nothing drawn;
- **a frame**: collecting finished work, delivering input, laying out the rows on
  screen, emitting shapes;
- **tessellation**: egui turning those shapes into triangles.

Frames are timed idle (the same picture again), scrolling (one wheel notch a
frame: three new rows) and paging (`PageUp` or `PageDown` every frame: every row
new, so every piece of text laid out from scratch). Paging is the ceiling and the
figure to quote. A run of a condition is 400 frames, so its p99 is a real
percentile.

Every condition is run three times, with the other conditions in between, and
the table shows the fastest of the three. Nothing makes a frame take less time
than its work needs; several things can make it take more for a while. So the
fastest run is the best estimate of what the work costs, and a run that was
slower is a fact about the moment it was made in. When the runs of a condition
disagree, the harness prints every run's median under the table, and the worst
tail figure it quotes at the end is taken over every run, slow ones included.

Read the figures with these limits in mind:

- **This is CPU time only.** Uploading to the GPU and presenting are not
  measured: that needs a device, and neither the sandbox nor a CI runner has a
  display. The project's target is 8 ms at the 99th percentile for a *whole*
  frame. These figures show how much of that the CPU part uses. They do not show
  that the target is met, and this document does not claim it is.
- **Loading, sorting and filtering are not frame costs.** They run on worker
  threads. They are reported because they are what the user waits for, and as
  ranges because a handful of runs does not make a percentile.
- **`--check` compares; it does not budget.** It fails if a key press or a frame
  over 100,000 entries costs more than three times what it costs over 1,000,
  plus a small allowance, comparing the fastest run of each. A ratio measured in
  one process holds on a slow runner as well as a fast one; a limit in
  milliseconds would not.
- **`--check` sees a cost that is in every run, above its allowance.** Work that
  visits every entry is in every run, so it is caught. A slow moment is in one
  run, so it is reported and does not fail the build. And a cost under the
  allowance passes: one pass clearing a flag per entry on each key press is
  about 2 µs at 100,000 entries, the allowance for a key press is 20 µs, and
  that change goes through unnoticed — by this check and, as it stands, by the
  unit tests too.
- **On the Windows runner the runs do disagree, and why is not established.**
  See item 14 below.

The figures from the most recent run on each platform are in the `ci-log-windows`
and `ci-log-linux` refs, under `=== sift-bench --check ===`.

## What was found along the way

Most of what follows was found by running something rather than by reading it.

1. **Nine characters with no glyph.** The first slice drew arrows and icons as
   characters the font did not contain. They rendered as empty boxes. 0.2 draws
   icons from lines, and a test walks the interface through its states and asks
   the font about every character that reaches the screen.
2. **A key press that cost more in a bigger folder.** The cost harness showed a
   paging frame at 0.12 ms over 1,000 entries and 0.26 ms over 100,000, while
   scrolling stayed flat. Some of that was the test data (item 4); most was
   real. The selection kept one flag per row, and every cursor key cleared all
   of them and then scanned all of them twice to total a selection of one. It
   now remembers the range that can hold a selected row and visits only that. A
   key press is about half a microsecond at every size; with the old code back
   in, it is 1.2, 7.6 and 73 µs.
3. **A check that would not have caught it.** The first `--check` compared whole
   frames and would have passed the regression above — it was found by reading
   the table. A per-entry cost on the key press is hidden under the fixed cost of
   laying out a frame. The check now times the key press on its own, where the
   same regression is a hundredfold difference, and was confirmed to fail with
   the old code.
4. **Two benchmarks that flattered the large listing.** Folders sort first, and
   100,000 entries include nine thousand of them: scrolling from the top never
   left the folders, which are cheaper to draw. Then the synthetic names sorted
   by their text, so only the large listings ended in a long run of the longest
   name. Both made listing length look like it mattered, in opposite directions.
   The harness now measures at the end of the list, with names whose order is
   independent of their length.
5. **A wasted frame before every caret blink.** egui wakes one predicted frame
   early so that a frame is on screen by its deadline. For a blinking caret that
   means drawing a frame in which nothing has changed and another straight
   after. The adapter adds the same amount back; a test drives ten seconds of
   blinking and requires one frame per blink. (Without the fix that test counts
   324 frames for 19 blinks, but its clock advances a millisecond at a time. A
   real display cannot redraw faster than it refreshes, so there the waste is
   nearer one frame per blink.)
6. **A black console window.** The first slice was built as a console program,
   so starting it from Explorer opened a console beside the window. It is now a
   windowed program in release builds, and attaches to the terminal it was
   started from so that `--dump` still prints — unless its output was already
   redirected, which it leaves alone.
7. **A build script asking about the wrong computer.** `build.rs` guarded the
   resource code with `#[cfg(windows)]`. A build script is compiled for the
   machine doing the building, so that code was never compiled anywhere except
   on a Windows host — which is why every mistake in it cost a CI round trip. It
   now asks what the *target* is, at run time, and the resource file was
   generated and read back on Linux.
8. **A test that could not fail.** The group-icon test compared the width byte
   and the height byte against the width. Fixing that was not enough: every
   image in the test was square. It has a non-square image now.
9. **A workspace setting that silently did nothing.** Listing `"."` among a
   workspace's members makes cargo treat every path under it as a member, which
   overrides `exclude`. The std-only crates were being pulled into the outer
   workspace.
10. **Programs started in the wrong folder.** Opening a file launched its
    program in Sift's working directory. Explorer starts it in the file's own
    folder, and a script that refers to the files beside it expects that.
11. **A lockfile that never came back.** CI printed the resolved dependency
    graph outside the captured log, so it was never published and never
    committed. It now travels as a file of its own, and the one both platforms
    produced, byte for byte the same, is committed as `native/Cargo.lock`: the
    outer workspace builds with `--locked`.
12. **Two descriptions of the same resources.** `native/res/sift.rc` and
    `version.rc2` described the icon and version a second time, by hand, for a
    tool the build does not run. One named an icon file that did not exist; the
    other still said 0.1. They are gone, and a test keeps them gone.
13. **An address kept the way it was typed.** The first complete CI run printed
    the folder it had listed as `…/native/../assets`. The listing was right, so
    nothing failed, and that was the problem: a path was being kept exactly as
    it arrived, and three things read its text afterwards. The breadcrumbs grew
    a segment called `..`. Up, from `C:\Users\you\..`, led *into* `you`. And a
    tag is matched on the text of a path, so the same file reached the long way
    round had none. Typing `..` in the address bar did all of that on Windows,
    and typing `D:` gave a folder with no root, whose children were then
    `D:name`. Every path from outside — the command line, the address bar, the
    sidebar's places — now goes through one function (`nodeps/core/src/paths.rs`)
    before the application holds it, so `..` goes where Up goes and `D:` is
    `D:\`.

    Two more cases came from writing its tests, not from the report. A doubled
    separator and a `.` in the middle of an address are passed over by
    `Path::components()`, so they survive every comparison of paths and still
    change the text. With that one rule taken out, `/w//` lists the right
    folder and shows one tag where there are three.
14. **A check that mistook a bad moment for a trend.** The pull request that
    brought all of this in passed every check, twice, and was merged. The run on
    `main` minutes later, of the same files, failed: `sift-bench --check`
    reported that an idle frame cost 0.19 ms over 100,000 entries against
    0.03 ms over 1,000, and concluded that the cost grows with the listing.

    It does not, and the same log shows it. Scrolling and paging frames over the
    same 100,000 entries, which do everything an idle frame does and more, took
    0.035 and 0.072 ms. Set beside the three other Windows logs kept from that
    day (median of an idle frame, in ms):

    | Windows run of | 1,000 entries | 10,000 | 100,000 |
    |---|---|---|---|
    | `5556c7e` | 0.061 | **0.274** | 0.044 |
    | `b9a06c4`, on the push | 0.048 | 0.046 | 0.045 |
    | `b9a06c4`, on the pull request | 0.035 | 0.035 | 0.034 |
    | `0ecfd59`, on `main` | 0.030 | 0.028 | **0.193** |

    One whole run of 400 identical frames was five times slower in two of the
    four, at a different size each time. Only the application's half of the
    frame was slower; tessellation, timed inside the very same frames, was not,
    so it was not the machine being busy. In the four Linux logs it never
    happened. And in all four Windows logs, tessellation in the first
    measurement of the process was about twice as slow as in later ones.

    What is established is that the check was unsound: it took one run of each
    condition, so it could not tell a slow moment from the cost of the work. It
    now takes three, separated by the other conditions, and compares the
    fastest (see Measured). That was then tested from both sides: with one run
    made slower by the amount CI saw, it passes and says the runs disagreed;
    with every run made slower, or with a frame that really does visit every
    entry, it fails.

    What is **not** established is the cause. The best explanation found is the
    Windows heap: a buffer of more than about 16 KB that is allocated and freed
    every frame is not served from its fast lists, and when such a block sits at
    the top of the heap, each frame can commit its pages and give them back
    again. That would slow allocation-heavy code and nothing else, come and go
    with the layout of the heap, and be at its worst when the process is young
    and the heap is small. It fits every row above. It has not been measured,
    and it could be wrong. If it is right, a real window pays the same 0.1 to
    0.2 ms now and then, and the remedy is to keep the frame's buffers between
    frames instead of building them afresh. The harness now prints which run
    was slow and which half of the frame, on every run, so the logs will say
    whether it is always the first.

15. **A version that was there and could not be read.** The first time CI
    installed Sift and asked Windows what it had installed, the answers were
    blank: no version, no description, no publisher. The version resource was
    in the file; the linker had accepted it and nothing had ever asked for it
    back. Its outermost block is a structure called `VS_VERSIONINFO`, and the key
    that block has to carry is spelled `VS_VERSION_INFO`, with one more
    underscore; Windows looks the block up by that key. With the structure's
    name written there, the linker took it, the file carried it, and Windows
    read none of it. The unit test asserted the wrong spelling and the golden
    file contained it, so both agreed with the code. The `sift.exe` of 1.1.0
    was built that way. What found it was not a better test of the bytes but
    asking the system the bytes are for, and the resource check now does that
    for every executable it is given.
16. **A window the test machine cannot open.** CI also started the installed
    program, for the record, and it ended at once: `Failed to create wgpu
    adapter, no suitable adapter found`. The manifest's comment said wgpu draws
    through Direct3D 12 on Windows, which Windows can also provide in software
    on a machine with no graphics card. It does not: eframe's `wgpu` feature
    brings wgpu with its Vulkan and OpenGL back ends and without its Direct3D
    one, which a program gets by naming wgpu itself. The lockfile says the same
    to anyone who asks it: the two packages only that back end needs are not in
    it. So the window needs a graphics driver that offers Vulkan or OpenGL. The
    driver of any real graphics card does; Windows' basic display driver and
    many virtual machines do not. Two things follow. Started from the Start
    menu on such a machine, the program used to do nothing at all, because a
    windowed program's messages have nowhere to go; it now says why in a
    dialog, and CI starts it through its shortcut to see that it does. And the
    comment, and the README's table, said something nobody had checked. Adding
    Direct3D means a fourth third-party crate named in a manifest, and has not
    been done.
17. **A dialog that is not shown without its picture.** The dialogs use the
    program's own icon. A task dialog told to show an icon that is not among
    the program's resources does not go without one; the call fails, with
    "the specified resource type cannot be found in the image file". The setup
    program has the icon and was fine. The test program that shows the same
    dialogs has only a manifest, and failed. A program built without its
    resources should still be able to ask its question, so the dialog now
    checks for the icon first and leaves the picture out if it is not there.
18. **Licences that are not in the box.** The licences Sift's dependencies are
    under ask for their text to travel with every copy, so the notices are
    written from the licence files inside each package. Of the 154 packages
    the program is built from, twenty are published with no licence file at
    all. Eight are egui's: each manifest lists `../LICENSE-MIT`, and a file
    outside a package's own folder is not published with it. One more has its
    file in its repository only. For those nine the files are kept in
    `native/notices/`, each with where it came from, tied to the package's
    version so that an update makes someone look again. Ten offer Apache-2.0,
    whose text names no one and is the same for every project, and are credited
    under that text. The last names CC0 in its manifest and had no file
    anywhere at the version used; the `LICENSE` now in its repository is a
    different licence, added later, and copying it would have credited the
    package under terms it was not published under. It is credited under the
    CC0 text. A package under MIT or BSD alone, published without its file,
    would stop the build: those texts open with the authors' own copyright
    line, which nobody else can supply. The list itself was also wrong at
    first, in the generous direction: the dependency graph cargo describes is
    drawn without regard to which features are switched on, and named 171
    packages, seventeen of which nothing compiled. The list is now what cargo
    compiled.
19. **A drive missing from the address bar.** Found by the first person to open
    the window, by looking at it. The screenshot is of a home folder on `C:`,
    and its address bar begins with a gap: the crumb for `C:\` is there,
    exactly as wide as its label, clickable, and empty. A crumb's width is its
    label's width plus padding. The label was then fitted to that width less
    the padding, and in floating point `(w + 16) - 16` is not always `w`. When
    it comes back a hair smaller, the label is a hair too wide for its own
    crumb, and it is cut short to make room for an ellipsis. A long name loses
    its last letters. `C:\` has none to spare, and when not even one character
    fits beside the ellipsis, nothing is drawn. Which labels lose depends on
    the font, its size and the display scale: with the fonts Sift ships,
    roughly one in six, and at 100% `C:\` is one of them, which makes it the
    first thing most people saw. `Desktop` was `Deskt…` at the same scale. It
    is in 1.1.0 and 1.2.0. Every test had passed, for two reasons. The core's
    tests measure text with a font in which every character is half an em
    wide, and sums of halves are exact, so a layout that is wrong only by a
    rounding error is never wrong under it. And the adapter's tests, which use
    the real fonts, had never asked what the address bar had drawn. A crumb
    that has its whole width is now drawn as it is named, with nothing fitted;
    only one that the end of the bar cuts short is fitted. The core is tested
    with a font of uneven widths as well, and the adapter draws every drive
    root from `A:` to `Z:` and twenty-three ordinary names with the real fonts
    at five display scales. The other places that fit text were read again:
    each fits it to room taken from the window's geometry, not worked back from
    the text. What this says about the tests is the part worth keeping: a
    test font that is too regular hides a whole class of error, and no number
    of green runs is evidence about a thing no test looks at.
20. **A size with its first digit cut off.** Each column of the list was a
    fixed share of the row, and a size is drawn against the right of its
    column and clipped to it. In a narrow window the share is narrower than
    the number, and what the clip took was the front: a file of 118 MB read
    `18 MB`, which looks like a size and is the wrong one. Dates lost their
    ends and `Folder` its last letters. It had been so since the list was
    written, in every release, and nowhere exotic: at 683 px wide, half of a
    common laptop screen, `118 MB`, `59 min ago` and `Folder` were all cut at
    100% scale. It was seen in a picture of the narrowest window Sift allows,
    drawn to check something else (item 21). The size, the date and the kind
    are now never narrower than the widest thing they show: 60, 72 and 48 px,
    from measuring with the real fonts. What that takes comes out of the tags
    and then the name, which can be shortened and says so with an ellipsis.
    The adapter's test lays out the widest cells with the real fonts at nine
    widths and five display scales and asks whether any ink leaves its column.
21. **Faults that only a picture showed.** File operations gave the status bar
    new states: an operation running, how far it has got, a Stop button, what
    is said at the end. There is no display where this is written, so each
    state was drawn to a picture from the layout, with the real fonts, and
    looked at. Three things were wrong that every test had passed over. A
    message had the right-hand two fifths of the bar, and one longer than that
    was cut with an ellipsis before it reached its reason: what had failed,
    and not why. The notice "Wait for the operation in progress to finish, or
    stop it" stayed drawn over "Stopping…" after Stop was pressed, and
    outlived the operation. And Stop was offered for a rename and a new
    folder, which are one system call each and cannot be stopped. Item 20 was
    in the same pictures. They are pictures made by the code under test, of
    states its author chose: not a screen, and not a person using it. They are
    also the second time, after item 19, that looking found what asserting
    had not.
22. **`Ctrl`+`V` does not arrive when the clipboard holds files.** egui-winit,
    which turns the window's events into egui's, keeps `Ctrl`+`V` for itself.
    It reads the clipboard's text and hands on a paste event. When the
    clipboard has no text, and a list of files is not text, it hands on
    nothing: no paste event and no key press. All that reaches Sift is the key
    being let go. So the adapter watches for exactly that. A release of `V`
    with no press and no paste seen, while `Ctrl` is held or within a second
    of it, is taken for the chord (`PasteWatch`, in
    `render-egui/src/input.rs`); `Shift`+`Insert` likewise. This comes from
    reading egui-winit's source at the version Sift builds against, and the
    tests feed in events as that source says they arrive. No key has been
    pressed in a window. If the reading is wrong, `Ctrl`+`V` does nothing with
    files on the clipboard, and *Paste* in the palette still works, which is
    one reason it is there.
23. **Windows says "to the Recycle Bin" and then destroys the file.** Delete
    rested on one thing: before each item, the shell tells a listener whether
    the item is going to the Recycle Bin, and Sift's listener stops the
    operation when it is not. That was tested with a file on a network path,
    which has no bin, and it held. Then a test was written to try the two
    cases a person can make in the bin's properties, on the build machine,
    changing the settings and putting them back. With the bin switched off,
    Windows said so and the listener stopped it. With the bin limited to 1 MB
    and a file of 3 MB, Windows said the file was going to the bin and then
    deleted it for good. Explorer asks before it does that. A program that has
    switched the shell's questions off is not asked, and the listener was told
    nothing it could act on. Sift reported it truthfully afterwards, which is
    no use to the file.

    So the listener is now the second of two checks. Before Windows is handed
    anything, Sift finds the drive of each item and the size Windows has
    recorded for that drive's bin; weighs each item, a folder with everything
    in it, in whole clusters; and goes ahead only if everything asked for on a
    drive is smaller than its bin, together. Together, because a full bin is
    understood to make room by dropping what it has held longest, and that
    must not be the item before it in the same request. Where no size can be
    read, nothing is handed over, which rules out every network place. The
    test has seven cases now and its log is the evidence: a file, a folder,
    and two files that fit singly and not together are each refused with
    everything still in place; a file that does fit a bin of 1 MB still goes
    to it; and with no settings recorded at all, Windows wrote its own back
    when asked, and the file was recycled.

    What this is not is knowledge of how Windows decides. The limit is read
    from where Windows keeps it for the current user
    (`BitBucket\Volume\{…}\MaxCapacity` in the registry), which is not a
    documented interface. The comparison Windows makes is not known to the
    byte, so Sift's is the stricter. And that a full bin drops its oldest has
    not been tried. What it was found by is worth keeping: a test that asked a
    question instead of asserting an expectation, on a machine that could be
    thrown away, before any person had deleted a file with Sift.
24. **What the first run on Windows found besides.** Twenty-three tests were
    written for Windows where Windows cannot run, several of them asserting
    what the shell was expected to report. All twenty-three passed as written.
    What failed were two tests that run everywhere, and only in what they
    expected: each compared text with a path spelled `/w/notes.md`, and on
    Windows a folder joined with a name is `/w\notes.md`. Clippy, which cannot
    run where this was written either, had one thing to say, many times
    over, all of it in tests. And one test returned quietly when it found no
    second drive, so its passing said nothing; on a build machine it now fails
    instead.
25. **A count of what was not there.** The status bar counted the folders, the
    files and the bytes of everything in the folder, and then said how many
    of those were hidden. At the root of a system drive it read
    `29 folders · 16 files · 9.5 GB · 35 hidden`, above a list of nine folders
    and one file of 942 KB. Every number was right, and the tests said so:
    each compared the line with the sum over the folder, which is what the
    line was. None asked whether a person who reads the list and then the
    line under it finds that they agree. It was seen in the second pictures
    anyone sent. The counts are now of the rows listed. They are made in the
    pass that chooses the rows, so those of a large folder still come from
    the worker that orders it, and installing an order costs the thread that
    draws nothing more. A filter is said to match out of what is not hidden,
    because it does not look among what is.
26. **A file manager that could be asked only by key.** 1.3.0 put every file
    operation behind a key or the command palette, and its notes said so. The
    first person to open it expected what File Explorer offers, which is to
    right-click files and folders and to drag and drop them. It offered
    neither, and he tried no file operation at all. No test could have found
    this: every command worked, by the only road there was to it. The menu that followed
    adds no operation. Each entry is a command that was there, run the way
    its key runs it. What is new, and tested, is everything around that:
    - *What a right-click selects is what Explorer's selects.* A row that is
      not selected becomes the selection. A row inside a selection leaves it
      as it is, and becomes the one a rename or an open is about. The empty
      part of the list selects nothing, and its menu is about the folder.
    - *Paste is in the folder's menu and not in a row's.* Explorer's Paste on
      a folder means "into this folder", and Sift's pastes into the folder on
      screen. Offered on a row it would have read as one and done the other.
    - *No key reaches the list under an open menu.* The menu has the keyboard
      until it closes, so `Del` pressed at a menu is never a delete.
    - *A menu is never about rows other than the ones it opened on.* A folder
      asked for, a folder arriving, another order or another window size
      closes it. The second of those was missed at first: a menu opened while
      a folder was on its way stayed open when the folder arrived, over rows
      it had not been opened on. A list left out of date by a file operation
      waits for the menu, as it already waited for a name being typed.
    - *Whether an entry can be chosen is asked when it is drawn and when it is
      clicked*, not kept from when the menu opened.
    - *A corner of the menu stays at the pointer.* Where there is no room
      below or to the right it goes above or to the left, as a menu on
      Windows does. Moved back under the pointer instead, which is what it
      did at first, it left the pointer over an entry nobody had chosen.
    It was released before anybody had seen it on a screen, having been
    looked at in pictures (item 21). The first sight of it found item 27.
27. **An empty part of the list that was not there.** The folder's own menu,
    with New folder and Paste in it, opened on the empty part of the list,
    and the notes for 1.4.0 said to right-click there. The first picture of
    1.4.0 was of a home folder whose rows fill the window from the column
    headers to the status bar. It has no empty part, so nothing with the
    mouse could make a folder in it, or paste. Every test of the menu had
    used a folder of six rows. The menu of a row now ends with New folder and
    Paste, because a row is the one thing a full list always has. On a row,
    Paste names the folder it pastes into: "Paste into Downloads". Explorer's
    Paste on a folder pastes into the folder that was right-clicked, Sift's
    pastes into the folder on screen, and a bare "Paste" would have read as
    one and done the other. That was the reason item 26 gave for leaving
    Paste out of a row's menu, and it was a reason to say where, not a reason
    to leave it out. The rest of the folder's menu still needs an empty part.
28. **Dragging, and what had to be decided before a press could be one.**
    Letting go over a folder asks for the move or the copy that paste asks
    for, so nothing about carrying it out is new. What is new is everything
    before that, and each of these was a choice:
    - *A press on a selected row waits for the button to come up.* A click on
      one of several selected rows selects it alone, and a drag from it
      carries all of them, and both begin with the same press. So the others
      stay selected while the button is down. The same for `Ctrl` on a
      selected row, which leaves the selection when the button comes up.
    - *Losing the window is not a release.* The button's release goes to
      whichever window took the keyboard. The adapter used to make one up, so
      that a scrollbar being dragged would be let go of. A made-up release is
      now a drop, of files, wherever the pointer happened to be. It is
      reported as a cancel, and a cancel puts nothing down.
    - *A drag that ends within 150 ms of the press is a slip.* A hand that
      moves during a click can carry a file onto the next row, and if that
      row is a folder the file is gone from the list. There is no undo.
    - *The folders Windows keeps track of are not moved.* Desktop, Documents,
      Pictures and the rest have entries that say where they are, and
      Explorer changes the entry when it moves one. Sift would move only the
      folder. The platform layer asks Windows which they are, and a drag does
      not move one, or a folder that holds one. It still copies them. The
      folder most people open first holds nearly all of them, and a drag is
      the easiest way there is to move a folder without meaning to. Cut and
      paste, rename and delete do not check yet.
    - *What is lit is what a release would be given.* The folder under the
      pointer is found in the finished hit map, after everything else is laid
      out, and asked whether it would take what is carried. The same question
      is asked again when the button comes up.
    - *Held at the top or the bottom, a drag scrolls the list.* The first
      folder anyone tried Sift on has most of its folders below the window.
    - *Within a drive it moves and onto another it copies*, as in Explorer,
      read from how the two paths are written. `Ctrl` and `Shift` decide
      otherwise, and are read when the button comes up.

    Files from another program are a different mechanism with the same end.
    The window toolkit registers the window with Windows as somewhere to
    drop files, unless told not to, and Sift had never told it anything: so
    every version until this one showed the copy pointer over its window and
    then did nothing with the files. That is from reading the toolkit's
    source. It reports which files were let go of and not where, and it
    answers "copy" to the program they came from, so they are copied, into
    the folder on screen, wherever in the window they land.

    Dragging out of the window is not done. It needs Windows' own
    drag-and-drop interfaces, which the toolkit does not offer.

    Nobody has dragged anything in a real window. It was looked at in
    pictures (item 21).

    From 1.5.0 to 1.6.0 the core had a second drag state machine, `dnd.rs`,
    and this did not use it. It came from work done at the same time and
    apart from this: targets, effects and a drop plan, with 13 tests and
    nothing calling it. Its rules were not these: there a drop was a move
    unless `Ctrl` was held, on whatever drive. One of the two had to go, and
    1.7.0 deleted it ([ROADMAP.md](../ROADMAP.md), at the top).

29. **A setup program that is not built here, and what installing with it
    found.** 1.8.0 replaces Sift's own setup program with CrimsonInstall,
    packed by its own instructions. The first run on Windows, with
    CrimsonInstall 0.8.0, packed it,
    installed Sift with it, and found every file, registry value and shortcut
    as it should be. It also found these, which neither program's tests had:

    - *The uninstaller does not know its name*
      (`uninstaller-forgets-its-name`). `Uninstall.exe` is the setup program
      without what was packed into it, and what was packed into it is also
      where it is told that it is Sift's. Without that, it takes itself for
      CrimsonInstall's sample program. Asked what it would remove, it reads
      `install.json` and answers correctly: Sift, Sift's registry entry,
      Sift's shortcuts. Then it removes the files, and looks for the sample's
      Start menu folder and the sample's registry entry, which are not there.
      Sift stays in the list of installed apps. CrimsonInstall tests that file
      on a machine that has no registry.
    - *An update fails on a running program, part of the way through.* The
      licence has been replaced by the time the program is tried.
    - *A removal of a running program says it succeeded*, and leaves it.
    - *A failure is reported in JSON that is not JSON.* The sentence has a
      Windows path in it, and its backslashes are not escaped.
    - *A line it does not know is ignored.* A misspelt key in
      `installer.toml` changes nothing and says nothing, so
      `test/installer.test.mjs` holds the file to the keys there are.
    - *It needs the C runtime that Windows has carried since 10*, where its
      own account names the one every Windows has. And it does not restrict
      where its DLLs are loaded from.

    1.8.0 is packed with 0.8.1, which was released while this was being
    done. Its installing and removing code is the same, and the same run
    finds the same things.

    The first of these was listed as stopping a release, and 1.8.0 was
    released with it ([The setup program](#the-setup-program) says how that
    came about). The rest are written there as what was given up. What is checked here is what CrimsonInstall does with
    Sift. Whether its window reads well is its own to answer, and one picture
    of it comes back with the log.

30. **Two entries of Explorer's, and a menu taller than its window.** The
    first person to use Sift expected Explorer's menu, and Sift's had none of
    what Explorer puts there. Two of those take no more than a word to
    Windows: *Open with…* and *Properties* are verbs the shell knows by name,
    as *Open* is. 1.8.0 has both, and `Alt`+`Enter` for the second, which is
    Explorer's key for it. Two things had to be found out first, and were
    found out without a person at a window:

    - *Whose thread the dialog is on.* Sift asks the shell from a worker that
      ends when the shell has answered, and a window dies with its thread. So
      on the build machine the Properties dialog is opened for real, by a
      thread that then ends, and is looked for again afterwards. It is still
      there: Windows puts it on a thread of its own.
    - *What Windows shows for a file that is gone.* A message box, which on a
      worker nobody would see or answer. So Sift looks first, and says that
      the file is missing itself.

    The eleventh entry made a row's menu 330 high, and the smallest window
    Sift allowed was 300. The test that the menu is whole inside the narrowest
    window failed, which is what it is for: the last entries would have been
    off the window, where they cannot be chosen. The window's least height is
    now 340.

31. **Live refresh, and the platform code it did not need.** A folder another
    program changed was not read again until `F5`. Now the folder on screen
    is watched, and a change is answered with a re-read down the same road
    `F5` takes, so the filter, the selection and the scroll are kept exactly
    as a manual reload keeps them: there is one merge, not two. The watch is
    an effect like any other and the change an event like any other; the
    core never learns what a watch is made of. On Windows it is
    `ReadDirectoryChangesW`, overlapped, on a thread of its own — the only
    new `unsafe`, in the one module that may hold it. A burst is gathered
    against a clock: nothing is reported until the folder has been quiet
    for a quarter of a second, and never later than two seconds after the
    first change, so a copy of a thousand files is one re-read. A burst too
    big for the buffer is reported as *many*, and *many* means read it all
    again, which is what a re-read does anyway. The watch follows the
    folder on screen, and is given up with the window. A watch that cannot
    be opened, or that fails, is written in the log and nothing more is
    said: the listing stays as it was, and `F5` works. Nothing polls.

    The same work took out of `sift-platform` what only the old setup
    program called — writing the registry, making a shortcut, finding the
    user's folders — with their tests. A search of the workspace found no
    other caller. The dialog beside them stays, because `sift.exe` asks
    through it, and so does the one registry read the Recycle Bin's size
    check needs. What the Windows watch does in a real window is
    Unverified: its gathering and answering are tested on Linux against a
    watch that is faked, it is type-checked for Windows, and the wait
    itself first runs in CI.

## What is deliberately not done

[native/README.md](../native/README.md) has the list a user would care about.
The ones that shape what comes next:

- **Legible names in every script.** The bundled fonts have no glyphs for
  Chinese, Japanese, Korean, Hebrew, Arabic, Thai or Devanagari.
- **Undo.** The engine has a transactional undo ledger; the native shell has no
  way to reach it. A delete can be taken back from the Recycle Bin, and nothing
  else can be taken back at all.
- **Replacing, merging, and deleting outright.** Left out on purpose until the
  operations that are there have been used (rule 10). Each needs a question
  put to the person, in a dialog the shell does not have yet. Until then Sift
  also does not delete on a network place, or anything larger than the Recycle
  Bin of its drive (item 23).
- **Drag and drop.** The first person to use Sift expected it, and a
  right-click menu, before anything else. The menu is written (item 26).
  Drag and drop leads the roadmap.
- **The real context menu** (`IContextMenu` and `TrackPopupMenuEx`). It is the
  strongest reason to be native at all: the menu belongs to the shell's own
  handlers.
- **Accessibility.** A drawn interface exposes nothing to a screen reader.
- **Writing metadata**, the other layouts.
- **Asking the disk what an address means.** An address is tidied as text: `..`
  is the folder Up goes to, which beside a symbolic link is not the folder the
  kernel would pick. A typed address keeps the capitalisation it was typed
  with, and `~` and `%VARIABLES%` are not expanded.
- **Direct3D.** The window is drawn through Vulkan or OpenGL (item 16). A
  machine that offers neither cannot open it.
- **Code signing.** Windows may warn before running the setup program, and say
  the publisher is unknown. It did not for the one person who has run it.
- **A person using it.** One person has installed it, opened it three times,
  and sent five pictures, which found items 19, 25, 26 and 27. One of them
  shows the right-click menu open. He has said that the menu's entries work
  and that copy, paste and delete work, and nothing more than that about any
  file operation. Nobody has dragged anything. The layout
  is otherwise tested as geometry, not as pixels. The setup program's window
  is CrimsonInstall's: CI opens it, writes down what a screen reader would be
  told, and takes a picture. Nobody has installed Sift through it by hand.

## The icon

`assets/` holds one source image and everything derived from it; `npm run icons`
regenerates the lot. The native build reads `assets/sift.ico` directly, so there
is one `.ico` in the repository rather than a copy that has to be kept in step.

One honest caveat: **the 16 px icon is a smear.** The artwork is four letters
plus two ornaments, and at 16 px that is roughly two pixels per glyph. It reads
cleanly at 32 px and up. A purpose-drawn 16 px mark — two letters, or the
ornament alone — is the right fix, and `tools/make-icons.sh` is where it belongs.

## Next

[ROADMAP.md](../ROADMAP.md) is the one list of what comes next, in order. It
begins with what 1.3.0 was released without: a person using the file
operations on Windows. The first person to open 1.3.0 expected a
right-click menu and drag and drop and found neither. The menu came in
1.4.0; drag and drop is next on the list.
