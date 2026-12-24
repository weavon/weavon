### Changed

- Convert text with `:name:`, a path such as `tokio::io::`, a typographic character in a GitHub heading, or a common HTML entity such as `&middot;` with less work. The program decompresses the emoji and entity tables only when a text can need them.

### Fixed

- Read each `outline`, `title`, `ownerName` and `dateModified` element of an OPML file at any place. A file without `opml` or `body`, with more than one top-level element, or with text before the first element keeps all of its outlines, as in Pandoc.
