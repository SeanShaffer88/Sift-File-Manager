"""Hybrid retrieval evaluation harness."""


def reciprocal_rank_fusion(rankings, k=60):
    """Fuse ranked id lists without comparing incomparable score scales."""
    scores = {}
    for ranking in rankings:
        for rank, doc_id in enumerate(ranking, start=1):
            scores[doc_id] = scores.get(doc_id, 0.0) + 1.0 / (k + rank)
    return sorted(scores.items(), key=lambda kv: kv[1], reverse=True)


def recall_at_k(results, relevant, k=10):
    top = {doc for doc, _ in results[:k]}
    return len(top & set(relevant)) / max(1, len(relevant))
