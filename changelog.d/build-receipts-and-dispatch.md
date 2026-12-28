### Changed

- `weavon build` checks inputs, images and outputs before reusing a page. It repeats warnings and honors `--fail-if-warnings`.
- Parallel folder builds start large files first and report results in discovery order. Use `--jobs 1` to process files in discovery order.
- Folder builds remove the oldest cache entries when the cache exceeds its size limit.
