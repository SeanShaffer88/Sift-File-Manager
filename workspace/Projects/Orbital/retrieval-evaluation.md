# Retrieval evaluation notes

We compare three pipelines on the same 412 queries: BM25 alone, dense vectors
alone, and a reciprocal rank fusion of the two with a late cross-encoder rerank.

## Results

| Pipeline | Recall@10 | MRR | Median latency |
|---|---|---|---|
| BM25 only | 0.61 | 0.44 | 4 ms |
| Dense only | 0.74 | 0.58 | 11 ms |
| RRF fusion | 0.83 | 0.67 | 15 ms |
| RRF + rerank | 0.86 | 0.72 | 24 ms |

The fusion consistently beats either retriever alone, which matches the
literature. Keyword search wins on exact identifiers (error codes, invoice
numbers, function names) while the dense retriever wins on paraphrases such as
"the paper about sparse attention".

## Chunking
Heading-aware chunking beat fixed 512-token windows by 6 points of recall. The
failure cases for fixed windows were tables that got cut in half.
