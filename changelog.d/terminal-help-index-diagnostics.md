### Added

- Read the CLI and MCP guide offline with `weavon help agent`.

### Fixed

- Show control characters and bidirectional overrides as visible symbols when printing document text to a terminal.
- Keep only styling codes in raw ANSI and reset the style at the end of each block.
- Skip preflight overlay reports when `weavon index` scans a folder.
- Name unsupported filters in warnings about skipped PDF content.
- Point to `weavon lint` for source line numbers when PDF/UA checks fail.
