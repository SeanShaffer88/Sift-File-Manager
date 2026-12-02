# Roadmap

What comes next for Sift, in order, beginning with what the latest release
has not had. This is the one list; the other documents point here. It is a
plan and not a promise: nothing on it has a date.

## Where things stand

| | |
|---|---|
| Latest release | **1.3.0.** File operations in the native shell (rename, new folder, delete to the Recycle Bin, copy, move), the address-bar fix, and whole sizes in a narrow window. A setup program installs it. Every file operation is behind a key or the command palette, and no person has used one yet. |
| On `main`, not released | **1.3.1.** The status bar counts what is listed, where it counted everything in the folder. |
| The release before | **1.2.0.** The native shell browses folders and opens files and changes nothing. It has a fault in the address bar: in a folder on `C:` the drive is not drawn. |
| The engine and the browser shell | As they were in 1.1.0. They run from source with Node 22. |

## What 1.3.0 has not had

1.3.0 is the first version that changes files, and it was released before any
person had used it. Tests stand behind it, on a real Windows machine, against
the real Recycle Bin and clipboard. One of them found Windows destroying a
file that every other test called safe ([NATIVE.md](docs/NATIVE.md), item 23).
Tests find what somebody thought to ask.

**What has happened since.** Its author installed 1.3.0, opened it, and sent
two pictures: a home folder, and the root of a drive. The address bar draws
the drive in both, which is ticked below. The status bar was counting things
it did not list, which is fixed on `main` ([NATIVE.md](docs/NATIVE.md), item
25). And no file operation was tried. What was looked for is what File
Explorer offers, a right-click menu and drag and drop, and Sift has neither:
everything on the list below is behind a key. That is why
[what comes next](#next-in-order) begins where it now does.

So the list stands, for whoever uses it next:

1. **Someone uses it on Windows, on files that do not matter.** What to try:
   - [ ] `F2` renames, `Esc` gives up, and a name that is taken is refused
   - [ ] `Ctrl`+`Shift`+`N` makes a folder and lets it be named
   - [ ] `Del` sends to the Recycle Bin, and the item can be restored from there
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
a person using it would miss first. The first two lead because the first
person to use it looked for them before anything else. A file manager is used
with the mouse, and this one could be asked to change a file only by key.

1. **A right-click menu.** On a file, a folder, several things selected, or
   the empty part of the list: open, rename, copy, cut, paste, delete, new
   folder. Sift can do all of these already. The menu is so that doing them
   does not depend on knowing a key.
2. **Drag and drop.** Inside the window first: onto a folder in the list, a
   place in the sidebar, a step of the address bar. Then between Sift and
   Explorer, in both directions.
3. **Explorer's own entries in that menu**: Open with, Send to, Properties,
   and what other programs add. That is the shell's `IContextMenu`, which is
   not written.
4. **Undo for rename, copy and move.** A delete can be taken back from the
   Recycle Bin; nothing else can be taken back at all. The engine has an undo
   ledger and the native shell cannot reach it.
5. **Names in every script.** Names outside Latin, Greek and Cyrillic are
   drawn as empty boxes. The fix is the system's fonts as fallbacks, which
   needs no new dependency.
6. **The time a frame takes, measured on a real device.** The 8 ms target is
   not claimed for the native shell, because nothing measures the GPU's share.
7. **Live refresh.** A folder another program changes is not read again
   until `F5`.
8. **Replacing, merging and deleting outright, when asked for.** All three are
   left out on purpose. Each needs a question put to the person, in a dialog
   the shell does not have yet. This is also what would let Sift delete on a
   network place, and delete what is larger than the Recycle Bin.
9. **Progress for a delete**, and a way to stop one.
10. **A screen reader can read it.** The interface is drawn, not built from
    controls, and exposes nothing. This is not a small gap.
11. **Direct3D**, so that the window opens where there is no Vulkan or OpenGL:
    Windows' basic display driver, many virtual machines, some remote sessions.
12. **Code signing** for the setup program.
13. **Tags and colours changed from the native shell.** They are read-only
    there, from a snapshot the engine exports.

For the engine and the browser shell, known gaps with no place in the order
yet ([README.md](README.md), "Honest limits"): a real embedding model in place
of the feature-hashed one; an approximate index for a million chunks; the
Windows path for portable tags run on Windows; the browser tests committed.

## Not known

Things that a decision above rests on and nobody has established.

- Whether `Ctrl`+`V` reaches Sift in a real window when the clipboard holds
  files. It rests on a reading of the toolkit's source.
- Whether a full Recycle Bin makes room by dropping what it has held longest.
  Sift assumes so, which is why what is deleted together must fit together.
- Why Windows gave no warning before running the unsigned setup program.
- How the window looks at other display scales and on other graphics cards.
  Three pictures exist, of two folders on one machine.

## Rules the list has to keep

- The core uses the standard library only. Outside it there are three
  third-party crates: `eframe`, `egui`, `windows-sys`.
- `unsafe` stays in one module.
- Nothing in Sift contacts the network.
- A release is made by CI from a tag, with its setup program, and never by hand.
- Changing files must cost little when it goes wrong: nothing replaced,
  nothing deleted outright, nothing removed that was not copied
  ([NATIVE.md](docs/NATIVE.md), rule 10).
