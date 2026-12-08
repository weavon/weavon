#set page(margin: 1in)
#set text(size: 11pt)

= Release Readiness Note

Platform Engineering, 2026-12-05

== Summary

The quarterly document pipeline migrated from external TeX workers to a single
static binary. Median conversion time fell below 65 ms on 1 MB inputs while
peak memory stayed under 36 MiB.

Inline energy equivalence $E = m c^2$ and throughput ratio $r = T_0 / T_1$
confirm that per-document startup dominates short jobs.

== Checklist

- Verify SHA-256 checksums for all five release targets.
- Run offline PDF generation with an empty `PATH` under `--sandbox`.
- Archive reproducible artifacts with `SOURCE_DATE_EPOCH` pinned.

#table(
  columns: 4,
  [*Target*], [*Binary (MB)*], [*Archive (MB)*], [*Status*],
  [macOS ARM64], [9.32], [5.96], [Verified],
  [Linux x86_64], [13.70], [6.92], [Verified],
  [Windows x86_64], [12.07], [6.50], [Verified],
)

```rust
pub fn throughput(docs: usize, seconds: f64) -> f64 {
    docs as f64 / seconds.max(1e-9)
}
```
