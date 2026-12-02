# Assets

The Sift app icon, in every size and format the three front ends need.

```
sift-icon-source.jpg     the supplied artwork (1171×1201)
sift-icon-1024.png       master: square, rounded, transparent
icon-{16..512}.png       the raster ladder
sift.ico                 multi-image icon: 16, 20, 24, 32, 40, 48, 64, 128, 256
apple-touch-180.png      opaque 180×180, for iOS home screens
```

## Regenerating

```bash
npm run icons                      # or: tools/make-icons.sh [source.jpg]
node --test test/icons.test.mjs    # six checks, including the .ico directory
```

One script, one source. It crops the artwork to its badge, masks it to the corner
radius the bevel draws (0.267 of the edge), drops it to 1024 px and derives
everything else.

It is a bash script that calls ImageMagick 6's `convert`, and it has been run
on Linux only. On Windows it needs a bash, which means WSL or Git Bash, and
ImageMagick. WSL is the safer of the two: Windows has a `convert.exe` of its
own, which converts disks and not pictures, and under Git Bash the wrong one
can be found first. Nothing else in the repository needs a shell script. The
icons it makes are committed, so building or running Sift never runs it.

There is exactly one `.ico`. It used to be copied into `native/res/` for the
executable, which meant two files that had to stay equal; the native build now reads
`assets/sift.ico` directly, so drift is not possible rather than merely tested.

## What consumes these files

| File | Used by |
|---|---|
| `sift.ico`, `icon-*.png` | `native/build.rs` → `resgen` → the `.res` linked into `sift.exe` |
| `icon-*.png`, `sift-icon-1024.png` | `public/manifest.webmanifest` and `public/index.html` |
| `icon-256.png` | `native/src/main.rs` as `ICON_PNG`, for the window itself and Alt-Tab |

They are served by the engine at `/favicon.ico` and `/img/*`, mapped straight
from this directory rather than copied into `public/`, so there is exactly one set
of bytes to keep in step. That mapping is why `test/icons-served.test.mjs` exists:
the first version of it fell through to the SPA fallback and returned `index.html`
with a `200`, which looks like success in any log.

## Two notes on the artwork

**The badge is cropped, not outlined.** The source photo is a rounded badge on a
matching blue backdrop, so automatic matting eats into the panel — the interior and
the backdrop are within a few percent of each other. Cropping *inside* the drawn
bevel and rounding the result to the same radius keeps the artwork at full
strength and gives a clean edge. Don't "improve" this by flood-filling the
background; it was tried, and the result loses the bottom half of the f and t.

**16 px is a smear and that is expected.** Four letters, a keyhole, a magnifier,
a gear and a file outline need roughly 32 px to resolve. The 16 px entry exists
because Windows asks for it in the title bar and the taskbar; a purpose-drawn
16 px glyph would read better there, and is the obvious next improvement to this
set. It is not worth a separate mark unless the app ships with a small-icon-heavy
skin.
