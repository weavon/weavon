### Added

- Read exact editable text with `read --json`. Select a numbered section in a Word document, choose among matching paragraphs and get a receipt with `edit --json`.
- Retry an edit with `--request-id` or restore a verified backup with `edit undo FILE`.
- Verify a check bundle with `weavon verify evidence FILE`.

### Fixed

- Refuse redaction when a requested term is absent or the destination already exists. Keep undo copies out of search results.
- Read a pipe once in `check`. Report incomplete checks, searches and comparisons with exit code 2.
