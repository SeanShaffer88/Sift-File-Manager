# Local-first semantic search

## Constraints
Zero network calls. The threat model is a regulated customer who will run a
packet capture during the pilot. Any request to a cloud embedding API is a
disqualifying event, regardless of accuracy gains.

## Pipeline
Watch folders with a native directory watcher, extract text, chunk on heading
boundaries, embed with a small sentence model, persist vectors next to keyword
indexes, and fuse the two rankings with RRF.

## Sizing
A 384 dimensional model at roughly 4 ms per chunk means a 20,000 document corpus
indexes in about the time it takes to make coffee. Memory: 1.5 KB per vector, so
100,000 chunks is 150 MB on disk and far less in the page cache.

## The privacy argument
Local execution is not a marketing line here. It is the only version of the
feature that the target customer will accept.
