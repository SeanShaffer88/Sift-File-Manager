# The native shell

A second front end for Sift: a file manager window for Windows, written in Rust.
It browses the real file system without ever blocking the window on the disk, and
lays the tags and folder colours from the Sift engine over what it lists.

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

## Installing it

Every release from 1.2.0 on has `Sift-Setup-<version>-x64.exe` among its files,
and 1.1.0 was given one afterwards. The latest release is 1.2.0. What `main`
has gained since, a fix to the address bar, is not in a release yet.
It installs the shell for the person running it, without administrator rights:

| | |
|---|---|
| Files | `sift.exe`, `LICENSE.txt`, `THIRD-PARTY-NOTICES.txt` and `uninstall.exe`, in `%LOCALAPPDATA%\Programs\Sift` |
| Start menu | a shortcut, `Sift` |
| Installed apps | an entry, `Sift`, under the current user's registry key |

Run it again to update or repair. Remove Sift from Settings, Apps, Installed
apps, or with `uninstall.exe`. Without a person: `--quiet` installs,
`--uninstall --quiet` removes, and `--dry-run` prints every place that would be
written and writes nothing. Exit codes are 0 done, 1 failed, 2 not understood,
3 cancelled.

**It is not code-signed**, so Windows may say it does not know the publisher
and ask before running it: choose *More info*, then *Run anyway*. The one
person who has reported installing it saw no such warning. There is no choice
of folder and no install for all users.

To build the setup program yourself, on Windows:
`pwsh .github/scripts/build-installer.ps1` leaves it in
`native\target\installer\`. That is the script CI runs.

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
│ sift-install what installing, updating   │◀─────│ sift-setup         the setup program:    │
│              and removing mean           │      │                    carries the files     │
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
| `nodeps/core` | state and reducer, command registry, selection, text fields, layout, the scene vocabulary, the snapshot decoder, the driver | std | 164 on Linux, 167 on Windows |
| `nodeps/fs` | reading directories; one short-lived thread per request | std, core | 14 on Linux, 13 on Windows |
| `nodeps/resgen` | the Windows `.res` format | std | 19 |
| `nodeps/install` | what installing, updating and removing mean; it reaches the machine only through ports | std | 63 on Linux, 62 on Windows |
| `platform` | shell verbs, clipboard, drives and known folders; the registry, the Start menu shortcut and the dialog | core, `windows-sys` | 13 on Linux, 38 on Windows |
| `render-egui` | drawing a scene, translating input, measuring text | core, `egui` | 36 |
| `.` (`sift-native`) | the command line, `--dump`, and the window | core, fs, platform, render-egui, `eframe`; resgen to build | 12 on Linux, 11 on Windows |
| `setup` | the setup program: the files it carries, and what it says | install, platform; resgen to build | 5 |
| `bench` | the frame-cost harness | core, render-egui, `egui` | (it is the measurement) |

Counts are as of 1.2.1, the number `main` carries: 326 on Linux and 351 on
Windows, as CI ran them;
`cargo test` prints the current ones. Where the two platforms differ, it is
because some tests can only run on one — permission bits, symlinks and file
names that are not Unicode on one side; drive letters and shares, the hidden
attribute, the real shell, the clipboard, the registry and the dialogs on the
other.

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
| Files | `Enter` opens with the default program · `Ctrl`+`Shift`+`E` shows the item in Explorer · `Ctrl`+`Shift`+`C` copies its path |
| View | `Ctrl`+`H` hidden files · `Ctrl`+`K` or `Ctrl`+`Shift`+`P` command palette · `F12` diagnostics |
| Leave | `Esc` backs out one layer at a time · `Ctrl`+`Q` quits |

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
- **No file operations.** Nothing is copied, moved, renamed or deleted. This is
  a browser of files, not yet a manager of them.
- **No context menu.** The real one — the shell's own, with other programs'
  entries in it — needs `IContextMenu`, which is not written.
- **No screen-reader support.** The interface is drawn, not built from controls,
  and exposes no accessibility tree. This is not a small gap.
- **No live refresh.** A folder that changes on disk is not re-read until `F5`.
- **Tags and colours are read-only, and only as fresh as the snapshot.**
- **One layout, one window, one dark theme.** No dual pane, columns or tree; no
  tabs; no light theme or high-contrast mode.
- **No drag and drop, thumbnails, or search.**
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

**Seen once.** How it looks. There is no display where it was written, and for
two releases nobody had seen the window. The day 1.2.0 was released, its author
installed it at a Windows desktop, opened it, and sent a screenshot: a home
folder listed, drawn through Vulkan on an NVIDIA graphics card at 100% scale,
and laid out as the layout says it should be, except that the drive was missing
from the address bar. That was a rounding error every test had passed over. It
is in 1.1.0 and 1.2.0; the fix is on `main` and not yet in a release
([NATIVE.md](../docs/NATIVE.md), item 19). One picture of one folder on one
machine is all that is. Nothing in motion has been watched by
anyone: no key, no click, no opened file, no other display scale. The layout is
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
