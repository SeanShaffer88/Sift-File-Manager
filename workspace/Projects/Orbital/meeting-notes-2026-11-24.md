# Orbital sync — 2026-11-24

## Attendees
Priya Raman (PM), Tom Okafor (eng lead), Dana Whitfield (design), me.

## Decisions
The onboarding rewrite is deferred to Q1. The sparse-attention prototype stays
on the critical path because it cut inference latency by 38% on the long-document
benchmark. Tom owns the migration plan; Dana will redo the empty-state art once
the navigation change lands.

## Risks
Our retrieval evaluation set is still hand-labelled and only covers English
support tickets. If we ship the semantic search preview without a multilingual
slice, the German pilot customers will see worse results than keyword search,
which is the exact failure mode we got burned on last spring.

## Action items
- [ ] Tom: write up the sparse attention kernel notes before Friday
- [ ] Dana: prune the icon set down to 120 glyphs
- [ ] Me: instrument the indexing pipeline so p99 extract time is visible
