# Performance budget

| Operation | Budget |
|---|---|
| Enumerate 100k folder | 200 ms |
| New tab | 150 ms |
| Context menu | 50 ms |
| Memory after 10k listing | 80 MB |
| Frame during background churn | 8 ms p99 |

Anything over budget blocks the release. The budget is a product constraint, not
an aspiration: it is the reason the file engine is written before the features.
