# Milestone: the native shell

**Status:** first slice, green on Windows and Linux CI.
**Scope:** a second front end over the same engine, in Rust, with Win32 for shell
integration and a GPU UI.

## What "native" buys, and what it costs

The 1.0.0 architecture doc ends with *"a GPUI or Win32+Direct2D front end over the
same API is the path to native input latency and system integration."* This is
that front end. The engine did not change: it is still a local HTTP service with
SQLite, FTS5 and the vector cache. The native shell reads a binary profile the
engine writes, so it can paint a first frame without starting Node.

| | Web shell (1.0.0) | Native shell (this milestone) |
|---|---|---|
| Renderer | Browser compositor | egui on wgpu → D3D12 |
| Startup dependency | Node server + HTTP | one mapped file |
| Shell verbs | none | `ShellExecuteW` open / reveal |
| Context menu | in-app menu | intended to be the real shell menu (not yet) |
| Layouts | dual-pane, column, tree | single list + sidebar |
| Tests | 43 (engine) | 21 (profile, view, selection) |

## The four rules this milestone is built on

1. **No formatting on the paint path.** Every string a row shows is built when the
   listing is rebuilt. The web shell shipped a bug by breaking this (finding #7 in
   the README) and paid 12 ms p99 for it; here it is a test, not a convention.
2. **Strict decoding.** A profile that is truncated, has trailing bytes or an
   unknown version is rejected with a section and offset, not partially painted.
3. **Selection is arithmetic, not UI.** Anchor/lead/extend live in
   `selection.rs` with nine tests, because the failure mode of getting it wrong is
   deleting the wrong file.
4. **Win32 only where it is indispensable.** `ShellExecuteW` and the shell menu
   hand-off. Everything else stays portable so it can be tested on any OS.

## Measured on windows-latest

From `.github/workflows/native.yml`, artifacts and log ref `ci-log-windows`:

```
n=1000    build  1.0 ms | sort avg  0.81 ms | frame median 0.103 ms max 2.448 ms
n=10000   build  9.3 ms | sort avg  7.93 ms | frame median 0.106 ms max 1.747 ms
n=100000  build 90.3 ms | sort avg 86.78 ms | frame median 0.105 ms max 1.904 ms
```

Read this carefully, because it is easy to overclaim:

- **`frame` is the layout and shape pass for a 40-row viewport, measured headless.**
  It does not include rasterisation, present or vsync. It is flat across 1k and
  100k rows because rows arrive pre-formatted and only the viewport is laid out —
  which is the claim being tested.
- **`max` is the maximum of 30 frames, not a p99.** At n=30 a p99 *is* the
  maximum, and this repository already has a bug entry about that mistake.
- **`sort avg` is not interactive latency.** It is a full re-sort and re-format of
  every row on one thread. 87 ms at 100k rows is too slow to run on the UI thread;
  the plan is to move it to a worker and keep the last ordering until the new one
  arrives. Do not quote it as a frame cost.
- The 8 ms p99 *frame* budget from the brief is **not claimed** here. Proving it
  needs the shell's own instrumentation running against a real device.

## How it is verified

There is no Rust toolchain, no crates.io and no display where this was written,
so the honest answer to "does it build?" is "the runner says so."

- `windows-latest`: clippy with `-D warnings`, release build, 21 tests, the
  fixture decoded through the real binary, the bench, then `sift.exe` uploaded.
- `ubuntu-latest`: the same tests plus the bench, for the portable half.
- Both jobs tee their output and push it to `ci-log-windows` / `ci-log-linux`,
  because GitHub's log API is unreachable from the development sandbox
  (`results-receiver.actions.githubusercontent.com`). `git fetch origin ci-log-windows`
  is how the compiler's words get back.

That log channel is not a convenience. Without it this milestone could not be
developed from a sandboxed editor at all: each push would be one unknown bit.

## What is deliberately not done

- **The real context menu.** `IContextMenu::QueryContextMenu` + `TrackPopupMenuEx`
  is the correct route. The first draft used `ShellExecuteEx` with the `openas`
  verb, which opens the Open-with dialog — a different feature that looks adjacent.
  The function now returns a typed error instead of pretending.
- **Drag to other applications**, thumbnails, jump lists, jump-to-letter typing.
- **The other layouts.** Dual-pane, column and tree exist in the web shell and are
  the next slice here.
- **Writing metadata.** Tags and folder colours are displayed; edits still go
  through the web shell.
- **A real Windows desktop.** CI compiles and tests, but nobody has clicked this on
  a physical Windows machine yet. Treat the visual design as unproven until
  someone has.

## Next, in order

1. `IContextMenu` hand-off, because it is the main reason to be native.
2. Sorting on a worker with the old order kept until the new one arrives.
3. Dual-pane and column layouts, reusing `view::Model` per pane.
4. Drag and drop, including `IDropTarget` for files in from Explorer.
5. Frame instrumentation through the same `Ring`/`MIN_SAMPLES` rules the web
   shell uses, so the 8 ms claim can be made or withdrawn with evidence.
