#!/usr/bin/env bash
# Regenerate the whole icon set from the source artwork.
#
#   tools/make-icons.sh assets/sift-icon-source.jpg
#
# Run on Linux only so far. On Windows: under WSL, or Git Bash with ImageMagick
# first on the PATH. Windows has a convert.exe of its own, for disks.
#
# Requires ImageMagick 6 (`convert`). No SVG delegate, no rsvg, no Python — the
# rounded mask is written byte by byte below because the usual shortcut
# (`-draw "roundrectangle"`) needs the SVG delegate that a minimal container
# does not have.
#
# Why this exists: the artwork arrives as one 1171x1201 JPEG, and eight files in
# three places have to agree about it. Doing that by hand once is fine; doing it
# again after a redesign is how a 48 px icon ends up being the old logo.
set -euo pipefail

SRC="${1:-assets/sift-icon-source.jpg}"
OUT="$(cd "$(dirname "$0")/.." && pwd)/assets"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# The badge inside the source image. Measured from the artwork: the outer bevel
# starts at x=105 and y=36, and the interior — the part that should fill the
# frame at small sizes — starts at x=131, y=62.
BADGE_W=899
BADGE_H=1014
BADGE_X=131
BADGE_Y=62

# Corner radius as a fraction of the edge. Windows' own app icons use roughly a
# quarter of the width; 0.267 is what matches the bevel drawn in this artwork, and
# it was picked by comparing rendered candidates, not by taste.
RADIUS_FRAC=0.267

echo "source: $SRC"
convert "$SRC" -crop "${BADGE_W}x${BADGE_H}+${BADGE_X}+${BADGE_Y}" +repage \
  -gravity center -crop "${BADGE_W}x${BADGE_W}+0+0" +repage \
  "$TMP/square.png"

python3 - "$BADGE_W" "$RADIUS_FRAC" "$TMP/mask.png" <<'PY'
import struct, sys, zlib
w = int(sys.argv[1])
r = round(w * float(sys.argv[2]))
out = sys.argv[3]

def inside(x, y):
    cx = min(max(x, r), w - 1 - r)
    cy = min(max(y, r), w - 1 - r)
    if x == cx or y == cy:
        return True
    dx, dy = x - cx, y - cy
    return dx * dx + dy * dy <= r * r

rows = [bytes([0] + [255 if inside(x, y) else 0 for x in range(w)]) for y in range(w)]

def chunk(tag, data):
    return (struct.pack('>I', len(data)) + tag + data
            + struct.pack('>I', zlib.crc32(tag + data) & 0xFFFFFFFF))

png = (b'\x89PNG\r\n\x1a\n'
       + chunk(b'IHDR', struct.pack('>IIBBBBB', w, w, 8, 0, 0, 0, 0))
       + chunk(b'IDAT', zlib.compress(b''.join(rows), 9))
       + chunk(b'IEND', b''))
open(out, 'wb').write(png)
print(f'mask: {w}px, radius {r}px')
PY

convert "$TMP/square.png" "$TMP/mask.png" -alpha off -compose CopyOpacity -composite \
  -filter Lanczos -resize 1024x1024 "PNG32:$OUT/sift-icon-1024.png"

for s in 16 20 24 32 40 48 64 128 256 512; do
  # PNG32 forces an alpha channel: the 16 px size would otherwise come out as a
  # palette PNG, which one Windows-era viewer somewhere will render on black.
  convert "$OUT/sift-icon-1024.png" -filter Lanczos -resize "${s}x${s}" "PNG32:$OUT/icon-$s.png"
done

# iOS composites the touch icon onto its own background; transparent corners there
# look like a rendering fault rather than a design.
convert "$OUT/sift-icon-1024.png" -resize 180x180 -background '#1b1b1f' -alpha remove -alpha off \
  "PNG24:$OUT/apple-touch-180.png"

# .ico: ImageMagick builds a multi-image icon when given every size. 256 must be
# the last entry and stored as PNG, which it does automatically above 48.
convert "$OUT/icon-16.png" "$OUT/icon-20.png" "$OUT/icon-24.png" "$OUT/icon-32.png" \
  "$OUT/icon-40.png" "$OUT/icon-48.png" "$OUT/icon-64.png" "$OUT/icon-128.png" \
  "$OUT/icon-256.png" "$OUT/sift.ico"

# No copy for the native shell: build.rs reads assets/sift.ico directly, so there is
# one .ico in the repository and nothing to keep in step.

echo
ls -1 "$OUT"
echo
echo "verify with: node --test test/icons.test.mjs"
