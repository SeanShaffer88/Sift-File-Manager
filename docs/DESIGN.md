# Visual design

The design brief was narrow and specific: modern Fluent-adjacent materials with a
full dark mode, but none of the inconsistency people complain about — where a
legacy dialog, a modern dialog and a hover state look like three different
products.

## Materials

Three layered surfaces plus a colour wash. `--surf-0` is the window, `--surf-1`
is the main surface, `--surf-2` panels and rows, `--surf-3/4` are interaction
states. The "Mica" effect is a `.mica::before` element with three large, low-chroma
radial gradients at 5–13% opacity: enough to make flat panels feel like a single
material, not enough to compete with content.

Chrome (tab strip, toolbar, status bar) uses a translucent fill plus
`backdrop-filter: blur()` so scrolling content reads as *behind* the chrome rather
than clipped by it.

## Colour

Two independent systems, deliberately kept apart:

**The accent system** (`--accent`, a single indigo) marks *state*: selection,
focus, the active tab, the primary button. Never content.

**The user colour system** (folder colours, tag colours) marks *meaning*, and is
always user-assigned. It appears in a fixed three-place pattern so it is a scanning
aid rather than decoration:

1. the folder icon (solid),
2. the row background (a 12–20% gradient fading right, so text contrast never
   suffers),
3. the tab dot and the breadcrumb dot when you are inside the path.

Because it is scoped to a path and inherited downwards, colour answers "which
project am I in" at a glance, which is the whole point of the feature request.

**Match attribution** uses a third, semantic palette: blue for keyword, violet for
semantic, mint for both. These are the only colours that describe *why* something
appeared, and they are used nowhere else, so the badges are unambiguous.

## Type and density

System UI stack, 13 px base, with the same stack Windows itself resolves
(`Segoe UI Variable` → `Segoe UI` → platform fallback). File names are the only
bold-ish (560) text in a row; sizes and dates are tabular-numeric and muted so
columns align and scan vertically. Monospace is reserved for paths and metadata
payloads, where character alignment carries meaning.

Two densities: comfortable (34 px rows) and compact (27 px). The row height is a
CSS variable, which is also the measurement the virtualised list uses — one source
of truth for "how tall is a row".

## Motion

Short and directional: 90 ms for state changes, 160 ms for surfaces entering.
Sheets rise 10 px and fade; menus appear instantly because a menu that animates is
a menu that feels slow. `prefers-reduced-motion` collapses everything to 0.01 ms.

## Interaction rules the UI never breaks

1. **Nothing destructive happens without a sheet that says, in words, what will
   happen** — "Move 2 items to /Archive — the source will no longer exist" versus
   "Copy … the source is left untouched".
2. **Reversibility is stated at the point of action**, not discovered later.
3. **A blocked undo explains itself** in the same place it is offered, before you
   click.
4. **Every result says why it matched.**
5. **Loading is a skeleton in the shape of the thing**, not a spinner over the
   whole surface.
6. **The keyboard can reach everything** — the palette lists commands, the file
   list is arrow-navigable with shift-range, and every action has a shortcut shown
   beside it.

## Surfaces

| Surface | Shape | Where |
|---|---|---|
| Window | — | Mica wash behind everything |
| Panels | 9 px radius, 1 px `--stroke-soft` | main content, preview, list |
| Rows | full-bleed, 2 px accent bar when selected | list |
| Chips/pills | 999 px radius | tags, filters, scope toggles |
| Sheets | 18 px radius, `--shadow-3` | dialogs, queue, undo, benchmarks |
| Menus | 12 px radius, nested submenus flip to fit | context menus |

Chips carry the tag's own colour at ~18% background with a 32% border, so a
nested tag's leaf is legible on any surface in both themes.

## Dark and light

Both are first-class: the light theme is not an inversion. Surfaces, borders,
shadows, the match palette and the mark colour all have hand-picked light values
(the match blue shifts from `#7cc7ff` to `#0b74c4` so it stays readable on white).
`color-scheme` is set so native widgets follow.

## Deliberate omissions

- No icons-for-the-sake-of-icons: file types share a small icon family
  (folder / file / code / doc / rich / image / archive) rather than 60 bespoke SVGs.
- No per-row thumbnails in the list. Decoding images off the render path is a
  separate, cancellable background job, and a list that janks for thumbnails is the
  thing this product exists to avoid. Preview pane shows the image.
- No animation on scroll or hover-follow. A file list is read, not performed.
