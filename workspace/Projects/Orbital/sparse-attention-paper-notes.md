# Sparse attention: reading notes

Reference: "Efficient Attention with Learned Sparsity" (internal preprint).

## Core claim
Instead of attending to every token, the model learns a per-head routing mask so
each query only attends to a small set of key blocks. The reported win is a 3.4x
reduction in FLOPs at equal perplexity on long contexts.

## What I distrust
The ablation keeps sequence length fixed at 8k. Real documents arrive at 40k+,
and the routing overhead grows with block count. Also, no wall-clock numbers on
consumer CPUs, only on A100s.

## Why it matters for us
If the routing mask can be computed cheaply on CPU, the local-first indexer could
use it for passage scoring without a GPU. That would keep the whole semantic
search pipeline on the user's machine, which is the privacy promise.

## Quotable
"Learned sparsity is a scheduling problem, not an approximation problem."
