# Roadmap

What comes next for Sift, in order, beginning with what the latest release
has not had. This is the one list; the other documents point here. It is a
plan and not a promise: nothing on it has a date.

## Where things stand

| | |
|---|---|
| Latest release | **1.6.0.** Dragging inside the window: onto a folder in the list, a place in the sidebar, a step of the address bar. Files dragged in from Explorer are copied into the folder on screen. *New folder* and *Paste* in the menu of every row. A setup program installs it. Nobody had dragged anything in a real window when it was released, and nothing can be dragged out of it. |
| The release before | **1.5.0.** Eight ideas adopted from rustyfiles, in the engine and the browser shell: archives as folders, DirectLook, a name index, copy verify/speed cap/parallel, sessions and grouping and Git status and folder sizes and a treemap, bulk rename and redo and organizing rules, and palette frecency with address-bar commands. Its native shell behaves as 1.4.0's does: what it gained is a drag-and-drop state machine in the core that nothing calls. |
| Before that | **1.4.0.** A right-click menu with what Sift can already do, and a status bar that counts what is listed. Its author has used it: he said that the menu's entries work, and that copy, paste and delete work. |
| Earlier | **1.3.0.** File operations in the native shell (rename, new folder, delete to the Recycle Bin, copy, move), the address-bar fix, and whole sizes in a narrow window. Every file operation in it is behind a key or the command palette. |
| Earlier still | **1.2.0.** The native shell browses folders and opens files and changes nothing. It has a fault in the address bar: in a folder on `C:` the drive is not drawn. |
| The engine and the browser shell | Changed in 1.5.0, for the first time since 1.1.0. They run from source with Node 22. |

## What 1.6.0 has not had

A person dragging anything. Of the other file operations, one person has
used copy, paste and delete, and nobody has reported on the rest.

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

So the list stands, for whoever uses 1.6.0, with dragging added to it:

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
3. **Explorer's own entries in the right-click menu**: Open with, Send to,
   Properties, and what other programs add. The menu has Sift's commands
   only. The rest is the shell's `IContextMenu`, which is not written, and
   which cannot be tested without a window. With it: a menu on the sidebar
   and the address bar, and the Menu key. And a place for the folder's whole
   menu that is always on screen: in a list that fills the window, only
   *New folder* and *Paste* can be reached with the mouse.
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
14. **One drag-and-drop state machine in the core, not two.** 1.5.0 added
    `dnd.rs`: targets, effects and a drop plan, tested, and called by
    nothing. The dragging in 1.6.0's window was written at the same time and
    apart from it, and does not use it. Their rules differ: `dnd.rs` moves
    unless `Ctrl` is held, and the window copies onto another drive, as
    Explorer does. Either the window is rebuilt on `dnd.rs`, or `dnd.rs`
    goes. It is last because nobody using Sift would notice.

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
  Five pictures exist, of two folders on one machine.

## Rules the list has to keep

- The core uses the standard library only. Outside it there are three
  third-party crates: `eframe`, `egui`, `windows-sys`.
- `unsafe` stays in one module.
- Nothing in Sift contacts the network.
- A release is made by CI from a tag, with its setup program, and never by hand.
- Changing files must cost little when it goes wrong: nothing replaced,
  nothing deleted outright, nothing removed that was not copied
  ([NATIVE.md](docs/NATIVE.md), rule 10).
