# Architecture decisions

## ADR-001: no web runtime on the hot path
We rejected an Electron shell. The startup and memory costs are exactly what
this product exists to avoid. The renderer is hand written and adopts a frame
budget; only changed nodes are touched.

## ADR-002: strict thread isolation
Everything that touches disk or network runs off the UI thread. The UI receives
pre-computed batches. This is the single rule that prevents the "spinning
cursor" class of bug.

## ADR-003: tags in the file, index in the database
Tag assignments are durable metadata and are written to the file (NTFS ADS).
Keyword and vector indexes are rebuildable caches. Corrupt the index and the
user loses nothing but time.
