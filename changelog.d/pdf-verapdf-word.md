### Added

- `--pdf-check` tests that the rows of each table span the same number of columns. A PDF that fails the test does not claim PDF/UA-1.

### Fixed

- The rows of a tagged PDF table span the same number of columns, also when a source row is short, has empty cells, or is split across column bands.
