# Benchmark methodology

We measure five numbers, and we publish the code that produces them.

1. Time to enumerate a 100,000 entry folder.
2. Time to open a new tab in an existing window.
3. Time to build a context menu (must not touch disk on the UI thread).
4. Resident memory after listing 10,000 entries.
5. Frame cost while the file system is changing underneath us.

Every measurement uses five warm runs and reports the median, because the first
run pays for cold caches and inflating it makes the other numbers unreliable.
