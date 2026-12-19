### Fixed

- Stop three more long steps of a conversion soon after a cancel or a `timeout_ms` deadline. The DOCX writer now checks the cancel token and the deadline while it prepares the document body. The PDF reader checks them before each top-level block of a tagged PDF. The PDF writer stops its PDF/UA check at the next rule, where it ran all remaining rules before.
