### Added

- `weavon-core` adds `FsPackStore::accept_index`. It checks a new `index.json` against the last accepted index by rule 9 of ADR 0013, and keeps it in the file `index.signed` of the pack folder. A lock of the operating system makes two calls at the same time safe. An index with the `sequence` of the kept index and different bytes is an error.
- `weavon-core` adds `PublicKey::is_valid`. It is `false` for a key that is not a point of the curve or is a point of small order, for example the identity point.
