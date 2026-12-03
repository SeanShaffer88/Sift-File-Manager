# What each picture shows

Every picture here is of the **web app at 1.0.0**, taken on 2026-12-01 by a
script driving Chromium on Linux against the demo workspace. That script is
not in the repository.

None of them has been taken again since. So they do not show anything added
later, and where the app has changed they show how it was:

| Picture | Of | Still how it looks? |
|---|---|---|
| `01-home.png` | the list, the tree and the preview on the demo workspace | yes, as far as is known |
| `02-folder-inherit-preview.png` | a folder's colour inherited by what is inside it | yes |
| `03-search.png` | search results, with a badge on each saying which retriever found it | **no**: the badges read `semantic` here. Since 1.7.0 they read `fuzzy` |
| `04-columns.png` | column view | yes |
| `05-dual-pane.png` | dual pane | yes |
| `06-context-menu.png` | the right-click menu | no: 1.5.0 added entries for archives |
| `07-queue.png` | the operation queue | yes |
| `08-undo.png` | the undo history, with the guards of each step | yes |
| `09-tags.png` | the tag manager | yes |
| `10-settings.png` | the settings pane | no: 1.5.0 added settings for copying and for address-bar commands |
| `11-benchmarks.png` | the benchmark panel, after a run | yes; the numbers are that run's |
| `12-light-theme.png` | the light theme | yes |
| `13-100k.png` | the 100,000-file folder | yes |
| `14-palette.png` | the command palette, with search results | **no**: `semantic` again, and 1.5.0 added names and remembered picks |

"As far as is known" is the honest form of *yes*: nobody has compared them
with a running 1.7.0.

**There is no picture of anything 1.5.0 added**: archives as folders,
DirectLook, sessions, the treemap, bulk rename, organizing rules. Its notes say
which of those have never been seen in a browser at all.

**There is no picture of the native shell here.** The five that exist were
sent by the one person who has run it, of his own folders, and they are his.
What they showed is described in [NATIVE.md](../NATIVE.md) and the
[roadmap](../../ROADMAP.md): 1.2.0 with the drive missing from the address
bar, 1.3.0 with it drawn, and 1.4.0 with the right-click menu open.

To take them again someone has to run the app in a browser. A report with a
picture of 1.7.0 is welcome: [CONTRIBUTING.md](../../CONTRIBUTING.md).
