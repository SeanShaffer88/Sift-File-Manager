# Roadmap

What comes next for Sift, in order, and what the next release is waiting for.
This is the one list; the other documents point here. It is a plan and not a
promise: nothing on it has a date.

## Where things stand

| | |
|---|---|
| Latest release | **1.2.0.** The native shell browses folders and opens files, and a setup program installs it. It has a fault in the address bar: in a folder on `C:` the drive is not drawn. |
| On `main`, not released | **1.3.0.** File operations in the native shell (rename, new folder, delete to the Recycle Bin, copy, move), the address-bar fix, and whole sizes in a narrow window. |
| The engine and the browser shell | As they were in 1.1.0. They run from source with Node 22. |

## Before 1.3.0 is released

1.3.0 is the first version that changes files, and no person has used it.
Tests stand behind it, on a real Windows machine, against the real Recycle Bin
and clipboard. One of them found Windows destroying a file that every other
test called safe ([NATIVE.md](docs/NATIVE.md), item 23). Tests find what
somebody thought to ask, so before a release:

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
   - [ ] the address bar shows `C:\`
   - [ ] in a narrow window the sizes are whole
2. **What that turns up is fixed.**
3. **The release is made** by pushing the tag `v1.3.0`. CI builds the setup
   program, installs Sift with it on a Windows machine, and publishes. Not
   before 1 and 2.

## Next, in order

For the native shell. Each is its own piece of work, and the order is by what
a person using it would miss first.

1. **Undo for rename, copy and move.** A delete can be taken back from the
   Recycle Bin; nothing else can be taken back at all. The engine has an undo
   ledger and the native shell cannot reach it.
2. **Names in every script.** Names outside Latin, Greek and Cyrillic are
   drawn as empty boxes. The fix is the system's fonts as fallbacks, which
   needs no new dependency.
3. **The time a frame takes, measured on a real device.** The 8 ms target is
   not claimed for the native shell, because nothing measures the GPU's share.
4. **The right-click menu**, the shell's own, with other programs' entries.
5. **Live refresh.** A folder another program changes is not read again
   until `F5`.
6. **Replacing, merging and deleting outright, when asked for.** All three are
   left out on purpose. Each needs a question put to the person, in a dialog
   the shell does not have yet. This is also what would let Sift delete on a
   network place, and delete what is larger than the Recycle Bin.
7. **Progress for a delete**, and a way to stop one.
8. **Drag and drop.**
9. **A screen reader can read it.** The interface is drawn, not built from
   controls, and exposes nothing. This is not a small gap.
10. **Direct3D**, so that the window opens where there is no Vulkan or OpenGL:
    Windows' basic display driver, many virtual machines, some remote sessions.
11. **Code signing** for the setup program.
12. **Tags and colours changed from the native shell.** They are read-only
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
  One picture exists, of one folder on one machine.

## Rules the list has to keep

- The core uses the standard library only. Outside it there are three
  third-party crates: `eframe`, `egui`, `windows-sys`.
- `unsafe` stays in one module.
- Nothing in Sift contacts the network.
- A release is made by CI from a tag, with its setup program, and never by hand.
- Changing files must cost little when it goes wrong: nothing replaced,
  nothing deleted outright, nothing removed that was not copied
  ([NATIVE.md](docs/NATIVE.md), rule 10).
