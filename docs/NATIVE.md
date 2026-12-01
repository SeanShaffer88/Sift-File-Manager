# The native shell

**Version:** 0.2.0.
**Scope:** a second front end for Sift — a Windows file manager window in Rust —
that browses the real file system and shows the engine's tags and folder colours.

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

## How each boundary is held

A rule nobody checks is a preference. These are checked on every push.

**No third-party code in the core.** `native/nodeps` is a separate workspace.
CI runs `cargo test --offline --locked` there with `CARGO_HOME` pointing at an
empty directory. With no registry index and no cached crate, there is nothing a
third-party dependency could be resolved from, so adding one fails the build
rather than passing review. Its committed lockfile lists three packages and no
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
reads the finished executable and checks the icon group against the `.ico`.

## How it is verified

There are two sources of evidence, and they are not equally strong.

**CI is the compiler of record.** `.github/workflows/native.yml` runs on
`windows-latest` and `ubuntu-latest` with the official toolchain: the std-only
workspace with nothing to resolve from; clippy with warnings as errors on both
workspaces; every test; the real binary listing a real folder; the path from the
engine's database to a tagged row; and the cost harness. The Windows job also
makes the release build, reads the finished `sift.exe` for its resources, and
runs the boundary checks. Each job pushes its log to a `ci-log-<os>` ref, because
GitHub's log API is unreachable from where this was written and a red mark with
no text is not a feedback loop.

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
| The window (`eframe`) | type-checked against a stand-in | built and linked |
| clippy | not available | run, warnings are errors |
| Opening a file, revealing one in Explorer | — | not run: both open windows |
| How it looks | — | — |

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

## What is deliberately not done

[native/README.md](../native/README.md) has the list a user would care about.
The ones that shape what comes next:

- **Legible names in every script.** The bundled fonts have no glyphs for
  Chinese, Japanese, Korean, Hebrew, Arabic, Thai or Devanagari.
- **File operations**, and with them undo. The engine has a transactional undo
  ledger; the native shell has no way to reach it.
- **The real context menu** (`IContextMenu` and `TrackPopupMenuEx`). It is the
  strongest reason to be native at all: the menu belongs to the shell's own
  handlers.
- **Accessibility.** A drawn interface exposes nothing to a screen reader.
- **Writing metadata**, live refresh, the other layouts, drag and drop.
- **Asking the disk what an address means.** An address is tidied as text: `..`
  is the folder Up goes to, which beside a symbolic link is not the folder the
  kernel would pick. A typed address keeps the capitalisation it was typed
  with, and `~` and `%VARIABLES%` are not expanded.
- **A person at a Windows desktop.** Nobody has looked at this. The layout is
  tested as geometry, not as pixels.

## The icon

`assets/` holds one source image and everything derived from it; `npm run icons`
regenerates the lot. The native build reads `assets/sift.ico` directly, so there
is one `.ico` in the repository rather than a copy that has to be kept in step.

One honest caveat: **the 16 px icon is a smear.** The artwork is four letters
plus two ornaments, and at 16 px that is roughly two pixels per glyph. It reads
cleanly at 32 px and up. A purpose-drawn 16 px mark — two letters, or the
ornament alone — is the right fix, and `tools/make-icons.sh` is where it belongs.

## Next, in order

1. System fonts as fallbacks, so names in any script are legible.
2. Someone running it on Windows, and whatever that turns up.
3. Frame instrumentation on a real device, so the 8 ms target can be claimed or
   withdrawn with evidence — and a profiler on the slow runs described in
   item 14, so that their cause is known rather than supposed.
4. The shell's context menu.
5. File operations through the engine's undo ledger.
6. An accessibility tree.
