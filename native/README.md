# The native shell

Sift 1.0.0 is a browser-rendered front end. Its own architecture doc named the
next 10× as *"a GPUI or Win32+Direct2D front end over the same API."* This is
that front end, in Rust, with the GPU path where the target platform puts it.

```
node tools/native-profile.mjs --dir workspace/Clients/Acme   # engine → binary profile
cargo run --manifest-path native/Cargo.toml --release         # window
cargo run -p sift-native --bin headless                       # frame bench, no display
```

## What is here

| Path | Role | Needs a window? |
|---|---|---|
| `tools/native-profile.mjs` | Emit the binary profile from SQLite | no |
| `native/src/profile.rs` | Decode it, strictly, borrowing the mapped bytes | no |
| `native/src/view.rs` | Turn entries into rows with every string precomputed | no |
| `native/src/shell.rs` | `ShellExecuteW`: open, reveal, the real context menu | Windows only |
| `native/src/app.rs` | egui on wgpu: virtualised rows painted into the viewport | yes |
| `native/src/bin/headless.rs` | Build/sort/frame costs at 1k, 10k and 100k rows | no |

Three of the six are pure and are tested on every operating system. That split is
not tidiness: it is what makes the milestone verifiable at all, because the place
this was written had no Rust, no crates and no display.

## Why a binary profile instead of the HTTP API

The point of a native shell is that the first frame does not wait for a process
to start. If the window opened and then asked a Node server for JSON, we would
have rebuilt the browser's startup path with more steps. So the engine writes a
sectioned binary file (documented at the top of `tools/native-profile.mjs`), and
the shell maps it: names are borrowed `&str` slices into the map, not 100k
`String` allocations before the first paint.

The format is versioned, every section is length-prefixed so unknown ones can be
skipped, and the decoder rejects truncated or trailing bytes rather than painting
a partial list. A file manager that shows *almost* the right metadata is worse
than one that refuses.

## Why egui and not hand-written Direct2D

Both are hardware accelerated on Windows — eframe's wgpu backend targets D3D12.
The difference is what happens when something is wrong. Hand-written D2D and
DirectComposition means COM vtable calls written against documentation, with no
compiler in the development environment and a ten-minute CI round trip per
mistake. That is not a design choice, it is a debugging strategy, and a bad one.

The Win32 dependency is kept where it is indispensable and nowhere else:
`ShellExecuteW` for the verbs, and the `IContextMenu` hand-off for the real
context menu — the one thing a browser genuinely cannot do, because the menu
belongs to the shell's own handlers (7-Zip, Git, "Send to", cloud placeholders).

If a later milestone moves to a custom D2D renderer, `app.rs` is the only file
that changes. The profile, view model, tests and shell verbs stay.

## Frame budget

The rule from the web shell carries over and is enforced by a test:

> **No formatting on the paint path.** Every string a row shows is built when the
> listing is rebuilt, off the frame. The paint loop lays out references only.

Rows are painted into the painter rather than composed from nested widgets, and
only the rows intersecting the viewport are emitted, so a 100k-row folder costs
the same per frame as a 100-row one.

`headless` measures what a GPU-less runner can: profile decode, sort per key, and
the layout+shape pass over a 40-row viewport. It does **not** measure
rasterisation or present. The 8 ms p99 figure from the web shell is not claimed
here until the shell's own frame instrumentation runs on a real device.

## Verified, and how

There is no Rust toolchain, no crates.io access and no display in the
environment this was written in. Saying "it builds" would therefore be a claim
with no evidence behind it, so the evidence is CI:

- `.github/workflows/native.yml` builds, clippy-checks and tests on
  `windows-latest`, decodes the fixture, runs the bench, and uploads `sift.exe`.
- A second job does the same on `ubuntu-latest` for the portable half, which is
  where the logic is actually edited.

A green run is the only thing that counts as proof here. The run for a given
commit is linked in the pull request.

## Measured on windows-latest

```
n=1000    build  1.0 ms | sort avg  0.81 ms | frame median 0.103 ms max 2.448 ms
n=10000   build  9.3 ms | sort avg  7.93 ms | frame median 0.106 ms max 1.747 ms
n=100000  build 90.3 ms | sort avg 86.78 ms | frame median 0.105 ms max 1.904 ms
```

`frame` is layout+shape for a 40-row viewport with no rasterisation or present, so
it is flat across 1k and 100k rows. `max` is the maximum of 30 frames, not a p99 —
at n=30 a p99 *is* the maximum. `sort avg` is a full single-threaded re-sort of
every row, which is why it is too slow to keep on the UI thread at 100k. Nothing
here supports the brief's 8 ms p99 frame target; that needs instrumentation on a
real device. See [../docs/NATIVE.md](../docs/NATIVE.md).

## Known gaps

- **Layouts.** The web shell has dual-pane, column and tree. The native shell has
  one list and a sidebar; the other layouts are the next slice.
- **Only two shortcuts are wired** (sort by name/size/modified) and the omnibar
  is a text field that does not yet parse. Everything else is drawn, not wired.
- **No drag and drop to other applications**, no thumbnails, no jump lists yet.
  Those are `shell.rs` work and are the reason to be native at all.
- **Tags are displayed, not edited.** The write path back to SQLite and NTFS ADS
  is still the web shell's.
- **Untested on a real Windows desktop.** The context menu in particular has a
  known trap: `openas` is not the context-menu verb. `IContextMenu::QueryContextMenu`
  plus `TrackPopupMenuEx` is the correct route and is the first item in the
  follow-up list, because the current call opens a dialog rather than the menu.
